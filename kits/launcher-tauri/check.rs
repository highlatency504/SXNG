use std::{
    env, fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
    thread,
    time::{Duration, Instant},
};
use sxng_launcher_core::{
    CacheMode, Library, Preferences, Runner, Session, SessionPhase, SessionSupervisor,
    TitleProfile, TitleProfiles, load_preferences, save_preferences,
};

static COUNTER: AtomicUsize = AtomicUsize::new(0);

#[test]
fn title_profiles_are_installation_specific_and_validated() {
    let fixture = Fixture::new();
    let library = Library::new(fixture.join("data"));
    let first = library
        .import(&fixture.exe("first.exe"))
        .unwrap()
        .imported
        .remove(0);
    let second = library
        .import(&fixture.exe("second.exe"))
        .unwrap()
        .imported
        .remove(0);
    let store = TitleProfiles::new(fixture.join("data"));
    let profile = TitleProfile {
        cache_mode: Some(CacheMode::Off),
        session_timeout_ms: Some(15000),
    };
    assert_eq!(store.get(first.id).unwrap(), TitleProfile::default());
    assert_eq!(store.save(first.id, profile.clone()).unwrap(), profile);
    assert_eq!(store.get(second.id).unwrap(), TitleProfile::default());
    assert!(
        store
            .save(
                first.id,
                TitleProfile {
                    cache_mode: None,
                    session_timeout_ms: Some(999)
                }
            )
            .is_err()
    );
    assert_eq!(
        TitleProfiles::new(fixture.join("data"))
            .get(first.id)
            .unwrap(),
        profile
    );
    store.save(first.id, TitleProfile::default()).unwrap();
    assert_eq!(store.get(first.id).unwrap(), TitleProfile::default());
}

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let path = env::temp_dir().join(format!(
            "sxng-tauri-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn join(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
    fn exe(&self, name: &str) -> PathBuf {
        let path = self.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::copy(env::current_exe().unwrap(), &path).unwrap();
        path
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn manifest(root: &Path, title: &str) {
    fs::write(root.join("MicrosoftGame.config"), format!(r#"
        <Game xmlns="urn:fixture">
            <Identity Version="1.2.3.4"/>
            <TitleId>1234ABCD</TitleId>
            <ShellVisuals DefaultDisplayName="{title}" Square480x480Logo="tile.png" SplashScreenImage="landscape.png"/>
            <ExecutableList><Executable Name="bin\synthetic.exe"/><Executable Name="invalid.exe"/></ExecutableList>
        </Game>
    "#)).unwrap();
}

#[test]
fn discovery_and_catalog_identity() {
    let fixture = Fixture::new();
    let exe = fixture.exe("games/package/bin/synthetic.exe");
    let _undeclared = fixture.exe("games/package/undeclared.exe");
    let standalone = fixture.exe("games/standalone/launch.exe");
    let package = fixture.join("games/package");
    fs::write(package.join("invalid.exe"), b"invalid").unwrap();
    fs::write(package.join("tile.png"), b"\x89PNG\r\n\x1a\n").unwrap();
    fs::write(package.join("landscape.png"), b"\x89PNG\r\n\x1a\n").unwrap();
    manifest(&package, "Synthetic fixture");
    let library = Library::new(fixture.join("data"));
    assert!(library.list().unwrap().is_empty());
    let imported = library.import(&fixture.join("games")).unwrap();
    assert_eq!(imported.added, 1);
    let game = &imported.games[0];
    assert_eq!(game.title, "Synthetic fixture");
    assert_eq!(game.title_id.as_deref(), Some("1234ABCD"));
    assert_eq!(game.version.as_deref(), Some("1.2.3.4"));
    assert_eq!(game.executable_path, exe);
    assert_eq!(
        game.artwork.as_ref().unwrap().landscape_path.as_deref(),
        Some(package.join("landscape.png").as_path())
    );
    assert!(
        library
            .artwork(game.id, false)
            .unwrap()
            .unwrap()
            .starts_with("data:image/png;base64,")
    );
    library.set_favorite(game.id, true).unwrap();
    manifest(&package, "Updated fixture");
    let updated = library.import(&exe).unwrap();
    assert_eq!(updated.added, 0);
    let entry = &updated.games[0];
    assert_eq!(entry.id, game.id);
    assert_eq!(entry.imported_at, game.imported_at);
    assert_eq!(entry.title, "Updated fixture");
    assert!(entry.is_favorite);
    assert_eq!(library.import(&standalone).unwrap().added, 1);
    assert_eq!(Library::new(fixture.join("data")).list().unwrap().len(), 2);
    fs::remove_file(exe).unwrap();
    assert_eq!(library.list().unwrap().len(), 2);
}

#[test]
fn existing_schema_and_unknown_version_are_preserved() {
    let fixture = Fixture::new();
    let exe = fixture.exe("legacy.exe");
    let path = fixture.join("game-library.json");
    let document = format!(
        r#"{{"Version":1,"Games":[{{"Id":"4bf598c3-d530-412c-a3f0-a54bb5bc8d43","Title":"Legacy fixture","ExecutablePath":{:?},"TitleId":null,"Version":null,"ArtworkPath":null,"ImportedAt":"2026-01-01T10:00:00.1234567+00:00","IsFavorite":true}}]}}"#,
        exe.to_string_lossy()
    );
    fs::write(&path, document).unwrap();
    let library = Library::new(&fixture.0);
    let entry = library.list().unwrap().remove(0);
    assert!(entry.is_favorite);
    assert_eq!(entry.id.to_string(), "4bf598c3-d530-412c-a3f0-a54bb5bc8d43");
    library.set_favorite(entry.id, false).unwrap();
    assert!(!library.list().unwrap()[0].is_favorite);
    for contents in ["{bad json", r#"{"Version":2,"Games":[]}"#] {
        fs::write(&path, contents).unwrap();
        assert!(library.import(&exe).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), contents);
    }
}

#[test]
fn rejected_manifest_and_concurrent_writers() {
    let fixture = Fixture::new();
    let first = fixture.exe("first.exe");
    let second = fixture.exe("second.exe");
    fs::write(fixture.join("MicrosoftGame.config"), r#"<!DOCTYPE Game SYSTEM "file:///unavailable"><Game><TitleId>bad</TitleId><ExecutableList><Executable Name="first.exe"/></ExecutableList></Game>"#).unwrap();
    let library = Library::new(fixture.join("data"));
    assert!(library.import(&fixture.0).unwrap().games.is_empty());
    let inputs = [first.clone(), first, second];
    let joins: Vec<_> = inputs
        .into_iter()
        .map(|path| {
            let root = fixture.join("data");
            thread::spawn(move || Library::new(root).import(&path).unwrap().added)
        })
        .collect();
    assert_eq!(
        joins
            .into_iter()
            .map(|job| job.join().unwrap())
            .sum::<usize>(),
        2
    );
    assert_eq!(library.list().unwrap().len(), 2);
    assert!(
        library
            .list()
            .unwrap()
            .iter()
            .all(|game| game.title_id.is_none())
    );
}

#[test]
fn existing_preferences_round_trip() {
    let fixture = Fixture::new();
    assert_eq!(
        load_preferences(&fixture.0).unwrap(),
        Preferences::default()
    );
    fs::write(fixture.join("launcher-settings.json"), r#"{"Language":"en","UseGlass":false,"Animations":false,"StartupPage":1,"StartMaximized":true}"#).unwrap();
    let mut prefs = load_preferences(&fixture.0).unwrap();
    assert_eq!(prefs.language, "en");
    assert!(prefs.start_maximized);
    assert!(!prefs.use_glass);
    assert!(!prefs.animations);
    assert_eq!(prefs.startup_page, 1);
    prefs.language = "es".into();
    assert_eq!(save_preferences(&fixture.0, prefs.clone()).unwrap(), prefs);
    assert_eq!(load_preferences(&fixture.0).unwrap(), prefs);
}

fn terminal(supervisor: &SessionSupervisor, id: impl std::fmt::Display) -> Session {
    let id = id.to_string();
    let start = Instant::now();
    loop {
        if let Some(session) = supervisor
            .snapshot()
            .into_iter()
            .find(|item| item.id.to_string() == id && item.ended_at.is_some())
        {
            return session;
        }
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "session timed out"
        );
        thread::sleep(Duration::from_millis(25));
    }
}

#[test]
fn runner_results_cancellation_and_restart() {
    let fixture = Fixture::new();
    let root = fixture.join("data");
    let runner = Runner::new(PathBuf::from(env::var_os("SXNG_TEST_RUNNER").unwrap()));
    let supervisor = SessionSupervisor::new(root.clone(), runner.clone()).unwrap();
    let library = Library::new(&root);
    let mut ids = Vec::new();
    for (name, expected, code) in [
        ("success.exe", SessionPhase::Completed, Some(0)),
        ("failure.exe", SessionPhase::Failed, None),
        ("nonzero.exe", SessionPhase::Failed, Some(7)),
        ("bad-report.exe", SessionPhase::Failed, None),
        ("hold.exe", SessionPhase::Cancelled, None),
    ] {
        let game = library
            .import(&fixture.exe(name))
            .unwrap()
            .imported
            .remove(0);
        let inspection = runner.inspect(&game).unwrap();
        assert_eq!(inspection.schema_version, 1);
        assert_eq!(inspection.entry_point_rva, 4096);
        let (sender, receiver) = std::sync::mpsc::channel();
        let started = supervisor.start_with_updates(game.clone(), sender).unwrap();
        let running = receiver.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(running.id, started.id);
        assert_eq!(running.phase, SessionPhase::Running);
        if name == "hold.exe" {
            thread::sleep(Duration::from_millis(150));
            assert!(supervisor.start(game).is_err());
            supervisor.cancel(started.id).unwrap();
            let cancelling = receiver.recv_timeout(Duration::from_secs(2)).unwrap();
            assert_eq!(cancelling.id, started.id);
            assert_eq!(cancelling.phase, SessionPhase::Cancelling);
        }
        let done = terminal(&supervisor, started.id);
        let event = receiver.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(event.id, started.id);
        assert_eq!(event.phase, done.phase);
        assert!(receiver.recv_timeout(Duration::from_secs(2)).is_err());
        assert_eq!(done.phase, expected);
        assert_eq!(done.guest_exit_code, code);
        assert_eq!(done.installation_id, started.installation_id);
        if name == "failure.exe" {
            assert!(done.detail.unwrap().contains("synthetic failure"));
        }
        ids.push(started.id);
    }
    let hold = library
        .import(&fixture.exe("hold.exe"))
        .unwrap()
        .imported
        .remove(0);
    let active = supervisor.start(hold).unwrap();
    supervisor.shutdown();
    assert_eq!(
        terminal(&supervisor, active.id).phase,
        SessionPhase::Cancelled
    );
    drop(supervisor);
    let reopened = SessionSupervisor::new(root, runner).unwrap();
    assert_eq!(reopened.snapshot().len(), ids.len() + 1);
    assert!(
        ids.into_iter()
            .all(|id| reopened.snapshot().iter().any(|session| session.id == id))
    );
}

#[test]
fn missing_runner_is_reported() {
    let fixture = Fixture::new();
    let library = Library::new(fixture.join("data"));
    let game = library
        .import(&fixture.exe("fixture.exe"))
        .unwrap()
        .imported
        .remove(0);
    let runner = Runner::new(fixture.join("missing-runner.exe"));
    assert!(!runner.available());
    let supervisor = SessionSupervisor::new(fixture.join("data"), runner).unwrap();
    assert!(supervisor.start(game).is_err());
    assert!(supervisor.snapshot().is_empty());
}
