use crate::storage::{lock, read, write};
use crate::{
    EffectiveProfile, GameInstallation, LauncherError, Result, Runner, RunnerError, TitleProfiles,
};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
    mpsc::{self, Sender},
};
use std::thread::{self, JoinHandle};
use uuid::Uuid;

const DOCUMENT: &str = "launcher-sessions.json";
const MAX_HISTORY: usize = 100;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum SessionPhase {
    Running,
    Cancelling,
    Completed,
    Failed,
    Cancelled,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Session {
    pub id: Uuid,
    pub installation_id: Uuid,
    pub title: String,
    pub phase: SessionPhase,
    pub started_at: String,
    pub ended_at: Option<String>,
    pub guest_exit_code: Option<u64>,
    pub detail: Option<String>,
    pub effective_profile: Option<EffectiveProfile>,
}

struct Active {
    session: Session,
    cancel: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
    updates: Sender<Session>,
}

#[derive(Default)]
struct State {
    active: Option<Active>,
    history: Vec<Session>,
    storage_error: Option<String>,
    closing: bool,
}

pub struct SessionSupervisor {
    root: PathBuf,
    runner: Runner,
    state: Arc<Mutex<State>>,
}

impl SessionSupervisor {
    pub fn new(root: PathBuf, runner: Runner) -> Result<Self> {
        let (history, storage_error) = match read(&root.join(DOCUMENT)) {
            Ok(history) => (history.unwrap_or_default(), None),
            Err(error) => (Vec::new(), Some(error.to_string())),
        };
        Ok(Self {
            root,
            runner,
            state: Arc::new(Mutex::new(State {
                history,
                storage_error,
                ..State::default()
            })),
        })
    }

    pub fn snapshot(&self) -> Vec<Session> {
        let state = self.state.lock().expect("session state");
        state
            .active
            .iter()
            .map(|active| active.session.clone())
            .chain(state.history.iter().cloned())
            .collect()
    }

    pub fn storage_error(&self) -> Option<String> {
        self.state
            .lock()
            .expect("session state")
            .storage_error
            .clone()
    }

    pub fn start(&self, game: GameInstallation) -> Result<Session> {
        let (updates, _) = mpsc::channel();
        self.start_with_updates(game, updates)
    }

    pub fn start_with_updates(
        &self,
        game: GameInstallation,
        updates: Sender<Session>,
    ) -> Result<Session> {
        let mut state = self.state.lock().expect("session state");
        if state.closing {
            return Err(LauncherError("The launcher is closing.".into()));
        }
        if state.active.is_some() {
            return Err(LauncherError("A session is already running.".into()));
        }
        if !self.runner.available() {
            return Err(LauncherError("The runner is unavailable.".into()));
        }
        let gate = lock(&self.root, "launcher-session.lock")?;
        let profile = TitleProfiles::new(&self.root).get(game.id)?;
        let session = Session {
            id: Uuid::new_v4(),
            installation_id: game.id,
            title: game.title.clone(),
            phase: SessionPhase::Running,
            started_at: Utc::now().to_rfc3339(),
            ended_at: None,
            guest_exit_code: None,
            detail: None,
            effective_profile: None,
        };
        let cancel = Arc::new(AtomicBool::new(false));
        let cancellation = cancel.clone();
        let shared = self.state.clone();
        let root = self.root.clone();
        let runner = self.runner.clone();
        let mut completed = session.clone();
        let worker_updates = updates.clone();
        let worker = thread::Builder::new()
            .name("sxng-session".into())
            .spawn(move || {
                let result = runner.run(&game, &root, &profile, &cancellation);
                completed.ended_at = Some(Utc::now().to_rfc3339());
                match result {
                    Ok(report) => {
                        let exit = report["guestExitCode"].as_u64();
                        completed.effective_profile =
                            serde_json::from_value(report["session"]["config"].clone()).ok();
                        completed.guest_exit_code = exit;
                        completed.phase = if exit == Some(0) {
                            SessionPhase::Completed
                        } else {
                            SessionPhase::Failed
                        };
                    }
                    Err(RunnerError::Cancelled) => completed.phase = SessionPhase::Cancelled,
                    Err(error) => {
                        completed.phase = SessionPhase::Failed;
                        completed.detail = Some(error.to_string());
                    }
                }
                let mut state = shared.lock().expect("session state");
                let saved = read::<Vec<Session>>(&root.join(DOCUMENT)).map(|previous| {
                    let mut history = previous.unwrap_or_default();
                    history.insert(0, completed.clone());
                    history.truncate(MAX_HISTORY);
                    history
                });
                match saved.and_then(|history| {
                    write(&root, DOCUMENT, &history)?;
                    Ok(history)
                }) {
                    Ok(history) => {
                        state.history = history;
                        state.storage_error = None;
                    }
                    Err(error) => {
                        state.history.insert(0, completed.clone());
                        state.history.truncate(MAX_HISTORY);
                        state.storage_error = Some(error.to_string());
                    }
                }
                state.active = None;
                let _ = worker_updates.send(completed);
                drop(gate);
            })?;
        state.active = Some(Active {
            session: session.clone(),
            cancel,
            worker: Some(worker),
            updates: updates.clone(),
        });
        let _ = updates.send(session.clone());
        Ok(session)
    }

    pub fn cancel(&self, id: Uuid) -> Result<()> {
        let mut state = self.state.lock().expect("session state");
        let active = state
            .active
            .as_mut()
            .filter(|active| active.session.id == id)
            .ok_or_else(|| LauncherError("The session is no longer active.".into()))?;
        active.cancel.store(true, Ordering::Release);
        active.session.phase = SessionPhase::Cancelling;
        let _ = active.updates.send(active.session.clone());
        Ok(())
    }

    pub fn shutdown(&self) {
        let worker = {
            let mut state = self.state.lock().expect("session state");
            state.closing = true;
            state.active.as_mut().and_then(|active| {
                active.cancel.store(true, Ordering::Release);
                active.worker.take()
            })
        };
        if let Some(worker) = worker {
            let _ = worker.join();
        }
    }
}

impl Drop for SessionSupervisor {
    fn drop(&mut self) {
        self.shutdown();
    }
}
