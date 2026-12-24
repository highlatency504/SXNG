use std::{
    env, fs,
    path::PathBuf,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
use sxng_launcher_core::{
    CacheMode, Library, Runner, SessionPhase, SessionSupervisor, TitleProfile, TitleProfiles,
};

fn main() {
    let arguments: Vec<_> = env::args_os().skip(1).map(PathBuf::from).collect();
    assert!(matches!(arguments.len(), 3 | 4));
    let cancel = arguments.len() == 4;
    let runner_path = &arguments[0];
    let guest = &arguments[1];
    let data = &arguments[2];
    let library = Library::new(data);
    let game = library.import(guest).unwrap().imported.remove(0);
    let runner = Runner::new(runner_path.clone());
    let inspection = runner.inspect(&game).unwrap();
    assert_eq!(inspection.schema_version, 1);
    assert_eq!(inspection.architecture, "x86_64");
    let profile = TitleProfile {
        cache_mode: Some(CacheMode::ReadOnly),
        session_timeout_ms: Some(12000),
    };
    TitleProfiles::new(data)
        .save(game.id, profile.clone())
        .unwrap();
    let prepared = runner.effective_profile(&game, data, &profile).unwrap();
    assert_eq!(prepared.cache_mode.value, CacheMode::ReadOnly);
    assert_eq!(prepared.session_timeout_ms.value, 12000);
    assert_eq!(prepared.cache_mode.origin, "commandLine");
    let saves = data
        .join("installations")
        .join(game.id.to_string())
        .join("saves");
    let payload = b"synthetic launcher session";
    fs::write(saves.join("seed.bin"), payload).unwrap();
    let supervisor = SessionSupervisor::new(data.clone(), runner).unwrap();
    let (sender, receiver) = mpsc::channel();
    let session = supervisor.start_with_updates(game, sender).unwrap();
    let running = receiver.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(running.id, session.id);
    assert_eq!(running.phase, SessionPhase::Running);
    if cancel {
        let started = Instant::now();
        while fs::metadata(saves.join("pid.bin"))
            .map(|meta| meta.len())
            .unwrap_or_default()
            != 4
        {
            assert!(
                started.elapsed() < Duration::from_secs(8),
                "synthetic guest did not become ready"
            );
            thread::sleep(Duration::from_millis(25));
        }
        supervisor.cancel(session.id).unwrap();
        let cancelling = receiver.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(cancelling.id, session.id);
        assert_eq!(cancelling.phase, SessionPhase::Cancelling);
    }
    let finished = receiver.recv_timeout(Duration::from_secs(10)).unwrap();
    assert_eq!(finished.id, session.id);
    assert_eq!(
        finished.phase,
        if cancel {
            SessionPhase::Cancelled
        } else {
            SessionPhase::Failed
        }
    );
    assert_eq!(
        finished.guest_exit_code,
        if cancel { None } else { Some(7) }
    );
    if !cancel {
        let effective = finished.effective_profile.unwrap();
        assert_eq!(effective.cache_mode.value, CacheMode::ReadOnly);
        assert_eq!(effective.session_timeout_ms.value, 12000);
    }
    assert_eq!(fs::read(saves.join("result.bin")).unwrap(), payload);
    assert!(receiver.recv_timeout(Duration::from_secs(2)).is_err());
    supervisor.shutdown();
    assert_eq!(supervisor.snapshot()[0].id, session.id);
    println!(
        "Actual engine runner: inspection, prepare, native guest and {:?} report verified.",
        finished.phase
    );
}
