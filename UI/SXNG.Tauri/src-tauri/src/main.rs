#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use serde::Serialize;
use std::{
    path::PathBuf,
    sync::{Arc, mpsc},
};
use sxng_launcher_core::{
    EffectiveProfile, GameInstallation, ImportResult, Inspection, Library, Preferences, Runner,
    Session, SessionSupervisor, TitleProfile, TitleProfiles, data_directory, load_preferences,
    save_preferences,
};
use tauri::{Manager, State, ipc::Channel};
use tauri_plugin_opener::OpenerExt;
use uuid::Uuid;

struct Launcher {
    root: PathBuf,
    runner: Runner,
    sessions: Arc<SessionSupervisor>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Bootstrap {
    games: Vec<GameInstallation>,
    preferences: Preferences,
    runner_available: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Sessions {
    sessions: Vec<Session>,
    storage_error: Option<String>,
}

fn error(message: impl std::fmt::Display) -> String {
    message.to_string()
}

#[tauri::command]
async fn bootstrap(state: State<'_, Launcher>) -> Result<Bootstrap, String> {
    let root = state.root.clone();
    let runner = state.runner.clone();
    tauri::async_runtime::spawn_blocking(move || {
        Ok(Bootstrap {
            games: Library::new(&root).list().map_err(error)?,
            preferences: load_preferences(&root).map_err(error)?,
            runner_available: runner.available(),
        })
    })
    .await
    .map_err(error)?
}

#[tauri::command]
async fn import_games(path: PathBuf, state: State<'_, Launcher>) -> Result<ImportResult, String> {
    let root = state.root.clone();
    tauri::async_runtime::spawn_blocking(move || Library::new(root).import(&path).map_err(error))
        .await
        .map_err(error)?
}

#[tauri::command]
async fn favorite(
    id: Uuid,
    enabled: bool,
    state: State<'_, Launcher>,
) -> Result<Vec<GameInstallation>, String> {
    let root = state.root.clone();
    tauri::async_runtime::spawn_blocking(move || {
        Library::new(root).set_favorite(id, enabled).map_err(error)
    })
    .await
    .map_err(error)?
}

#[tauri::command]
async fn artwork(
    id: Uuid,
    landscape: bool,
    state: State<'_, Launcher>,
) -> Result<Option<String>, String> {
    let root = state.root.clone();
    tauri::async_runtime::spawn_blocking(move || {
        Library::new(root).artwork(id, landscape).map_err(error)
    })
    .await
    .map_err(error)?
}

#[tauri::command]
async fn inspect_game(id: Uuid, state: State<'_, Launcher>) -> Result<Inspection, String> {
    let root = state.root.clone();
    let runner = state.runner.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let game = Library::new(root).get(id).map_err(error)?;
        runner.inspect(&game).map_err(error)
    })
    .await
    .map_err(error)?
}

#[tauri::command]
async fn title_profile(id: Uuid, state: State<'_, Launcher>) -> Result<TitleProfile, String> {
    let root = state.root.clone();
    tauri::async_runtime::spawn_blocking(move || {
        Library::new(&root).get(id).map_err(error)?;
        TitleProfiles::new(root).get(id).map_err(error)
    })
    .await
    .map_err(error)?
}

#[tauri::command]
async fn save_title_profile(
    id: Uuid,
    profile: TitleProfile,
    state: State<'_, Launcher>,
) -> Result<TitleProfile, String> {
    let root = state.root.clone();
    tauri::async_runtime::spawn_blocking(move || {
        Library::new(&root).get(id).map_err(error)?;
        TitleProfiles::new(root).save(id, profile).map_err(error)
    })
    .await
    .map_err(error)?
}

#[tauri::command]
async fn resolve_title_profile(
    id: Uuid,
    state: State<'_, Launcher>,
) -> Result<EffectiveProfile, String> {
    let root = state.root.clone();
    let runner = state.runner.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let game = Library::new(&root).get(id).map_err(error)?;
        let profile = TitleProfiles::new(&root).get(id).map_err(error)?;
        runner
            .effective_profile(&game, &root, &profile)
            .map_err(error)
    })
    .await
    .map_err(error)?
}

#[tauri::command]
async fn start_session(
    id: Uuid,
    confirmed: bool,
    updates: Channel<Session>,
    state: State<'_, Launcher>,
) -> Result<Session, String> {
    if !confirmed {
        return Err("Explicit confirmation is required to run trusted local software.".into());
    }
    let root = state.root.clone();
    let sessions = state.sessions.clone();
    let (sender, receiver) = mpsc::channel();
    let started = tauri::async_runtime::spawn_blocking(move || {
        let game = Library::new(root).get(id).map_err(error)?;
        sessions.start_with_updates(game, sender).map_err(error)
    })
    .await
    .map_err(error)??;
    tauri::async_runtime::spawn_blocking(move || {
        for update in receiver {
            if updates.send(update).is_err() {
                break;
            }
        }
    });
    Ok(started)
}

#[tauri::command]
fn cancel_session(id: Uuid, state: State<'_, Launcher>) -> Result<(), String> {
    state.sessions.cancel(id).map_err(error)
}

#[tauri::command]
fn sessions(state: State<'_, Launcher>) -> Sessions {
    Sessions {
        sessions: state.sessions.snapshot(),
        storage_error: state.sessions.storage_error(),
    }
}

#[tauri::command]
async fn set_preferences(
    preferences: Preferences,
    state: State<'_, Launcher>,
) -> Result<Preferences, String> {
    let root = state.root.clone();
    tauri::async_runtime::spawn_blocking(move || {
        save_preferences(&root, preferences).map_err(error)
    })
    .await
    .map_err(error)?
}

#[tauri::command]
fn open_project(app: tauri::AppHandle) -> Result<(), String> {
    app.opener()
        .open_url("https://github.com/highlatency504/SXNG", None::<&str>)
        .map_err(error)
}

fn main() {
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let root = data_directory()?;
            let runner = Runner::locate()?;
            let sessions = SessionSupervisor::new(root.clone(), runner.clone())?;
            let preferences = load_preferences(&root).ok();
            app.manage(Launcher {
                root,
                runner,
                sessions: Arc::new(sessions),
            });
            if let Some(window) = app.get_webview_window("main") {
                if preferences.is_some_and(|preferences| preferences.start_maximized) {
                    window.maximize()?;
                }
                window.show()?;
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            bootstrap,
            import_games,
            favorite,
            artwork,
            inspect_game,
            title_profile,
            save_title_profile,
            resolve_title_profile,
            start_session,
            cancel_session,
            sessions,
            set_preferences,
            open_project
        ])
        .build(tauri::generate_context!())
        .expect("SXNG launcher initialization failed");
    app.run(|handle, event| {
        if let tauri::RunEvent::Exit = event {
            handle.state::<Launcher>().sessions.shutdown();
        }
    });
}
