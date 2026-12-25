use std::{
    env, fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
    thread,
    time::{Duration, Instant},
};
use sxng_launcher_core::{
    BASE_PRESET, Backups, CacheMode, ControlSettings, FolderStore, GameInstallation, KeyTarget,
    Library, PadButton, Preferences, PresetAction, Presets, Runner, Session, SessionPhase,
    SessionSupervisor, StickCurve, StorageArea, TitleProfile, TitleProfiles, clear_storage,
    installation_directory, launch_profile, load_preferences, recover_preferences,
    save_preferences, storage_usage, system_info,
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
    assert!(!entry.is_trusted);
    library.set_trusted(entry.id, true).unwrap();
    let refreshed = library.import(&exe).unwrap();
    assert!(refreshed.games[0].is_trusted && refreshed.games[0].is_favorite);
    library.remove(entry.id).unwrap();
    let restored = library.import(&exe).unwrap().imported.remove(0);
    assert_eq!(restored.id, entry.id);
    assert!(!restored.is_trusted, "trust ends when the title is removed");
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
fn imports_are_validated_and_artwork_falls_back() {
    let fixture = Fixture::new();
    let package = fixture.join("Fixture");
    let exe = fixture.exe("Fixture/bin/synthetic.exe");
    let undeclared = fixture.exe("Fixture/undeclared.exe");
    let renamed = fixture.exe("Fixture/bin/synthetic.dat");
    let foreign = fixture.exe("Fixture/bin/other-machine.exe");
    let mut image = fs::read(&foreign).unwrap();
    let header = u32::from_le_bytes(image[60..64].try_into().unwrap()) as usize;
    image[header + 4..header + 6].copy_from_slice(&0xaa64u16.to_le_bytes());
    fs::write(&foreign, image).unwrap();
    let outside = fixture.exe("Standalone Fixture/launch.exe");
    for name in ["tile.png", "store.png", "landscape.png"] {
        fs::write(package.join(name), b"\x89PNG\r\n\x1a\n").unwrap();
    }
    let declare = |executables: &str| {
        fs::write(package.join("MicrosoftGame.config"), format!(r#"
            <Game><TitleId>1234ABCD</TitleId>
                <ShellVisuals DefaultDisplayName="Fixture x64" StoreLogo="store.png" Square480x480Logo="tile.png" SplashScreenImage="landscape.png"/>
                <ExecutableList>{executables}</ExecutableList>
            </Game>
        "#)).unwrap();
    };
    declare(
        r#"<Executable Name="bin\synthetic.exe"/><Executable Name="bin\synthetic.dat"/><Executable Name="bin\other-machine.exe"/>"#,
    );
    let library = Library::new(fixture.join("data"));
    for rejected in [&renamed, &foreign] {
        assert_eq!(library.import(rejected).unwrap().added, 0);
    }
    let scan = library.import(&package).unwrap();
    assert_eq!(scan.added, 1);
    assert_eq!(scan.games[0].executable_path, exe);
    let tile = |game: &GameInstallation| game.artwork.as_ref().unwrap().tile_path.clone();
    assert_eq!(tile(&scan.games[0]), Some(package.join("tile.png")));
    assert_eq!(
        library.import(outside.parent().unwrap()).unwrap().added,
        0,
        "a folder without a manifest declares nothing"
    );
    let standalone = library.import(&outside).unwrap().imported.remove(0);
    assert_eq!(standalone.title, "Standalone Fixture");
    let detached = library.import(&undeclared).unwrap().imported.remove(0);
    assert!(detached.title_id.is_none() && tile(&detached).is_none());

    let earlier = fixture.join("earlier");
    fs::create_dir(&earlier).unwrap();
    let id = "4bf598c3-d530-412c-a3f0-a54bb5bc8d43";
    fs::write(earlier.join("game-library.json"), format!(
        r#"{{"Version":1,"Games":[{{"Id":"{id}","Title":"Fixture x64","ExecutablePath":{:?},"TitleId":null,"Version":null,"ArtworkPath":{:?},"ImportedAt":"2026-01-01T10:00:00.1234567+00:00","IsFavorite":true}}]}}"#,
        scan.games[0].executable_path.to_string_lossy(),
        package.join("store.png").to_string_lossy()
    ))
    .unwrap();
    let upgraded = Library::new(&earlier).list().unwrap().remove(0);
    assert_eq!(upgraded.id.to_string(), id);
    assert_eq!(tile(&upgraded), Some(package.join("tile.png")));

    fs::remove_file(package.join("tile.png")).unwrap();
    let fallback = Library::new(fixture.join("fallback")).import(&exe).unwrap();
    assert_eq!(tile(&fallback.games[0]), Some(package.join("store.png")));

    declare(r#"<Executable Name="..\Standalone Fixture\launch.exe"/>"#);
    let escaped = Library::new(fixture.join("escaped"))
        .import(&package)
        .unwrap();
    assert_eq!(escaped.added, 0);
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
    assert_eq!(prefs.library_view, "grid");
    assert_eq!(prefs.library_sort, "recent");
    assert!(!prefs.controller_on_connect);
    prefs.language = "es".into();
    prefs.library_view = "list".into();
    prefs.library_sort = "playtime".into();
    prefs.controller_on_connect = true;
    assert_eq!(save_preferences(&fixture.0, prefs.clone()).unwrap(), prefs);
    assert_eq!(load_preferences(&fixture.0).unwrap(), prefs);
    assert_eq!(prefs.button_prompts, "auto");
    assert_eq!(prefs.interface_scale, 100);
    assert!(prefs.ambient_artwork);
    assert!(!prefs.minimize_on_launch);
    assert_eq!(prefs.accent, "aqua");
    assert_eq!(prefs.ambient_intensity, 100);
    assert_eq!(prefs.cover_size, "medium");
    assert!(!prefs.backup_before_session);
    for accent in [
        "blue", "violet", "pink", "orange", "lime", "artwork", "aqua",
    ] {
        prefs.accent = accent.into();
        let saved = save_preferences(&fixture.0, prefs.clone()).unwrap();
        assert_eq!(saved.accent, accent);
    }
    for size in ["small", "large", "medium"] {
        prefs.cover_size = size.into();
        let saved = save_preferences(&fixture.0, prefs.clone()).unwrap();
        assert_eq!(saved.cover_size, size);
    }
    prefs.accent = "unknown".into();
    prefs.cover_size = "unknown".into();
    prefs.ambient_intensity = 0;
    prefs.library_view = "unknown".into();
    prefs.library_sort = "unknown".into();
    prefs.button_prompts = "unknown".into();
    prefs.interface_scale = 900;
    let normalized = save_preferences(&fixture.0, prefs).unwrap();
    assert_eq!(normalized.button_prompts, "auto");
    assert_eq!(normalized.interface_scale, 130);
    assert_eq!(normalized.accent, "aqua");
    assert_eq!(normalized.cover_size, "medium");
    assert_eq!(normalized.ambient_intensity, 20);
    assert_eq!(normalized.library_view, "grid");
    assert_eq!(normalized.library_sort, "recent");
}

#[test]
fn damaged_preferences_are_set_aside() {
    let fixture = Fixture::new();
    let document = fixture.join("launcher-settings.json");
    assert_eq!(
        recover_preferences(&fixture.0),
        (Preferences::default(), None)
    );
    let chosen = Preferences {
        language: "en".into(),
        ..Preferences::default()
    };
    save_preferences(&fixture.0, chosen.clone()).unwrap();
    assert_eq!(recover_preferences(&fixture.0), (chosen.clone(), None));
    for damaged in ["", "{", r#"{"UseGlass":"yes"}"#] {
        fs::write(&document, damaged).unwrap();
        assert!(save_preferences(&fixture.0, chosen.clone()).is_err());
        let (preferences, reason) = recover_preferences(&fixture.0);
        assert_eq!(preferences, Preferences::default());
        assert!(reason.is_some_and(|reason| !reason.is_empty()));
        assert!(!document.exists());
        assert_eq!(
            fs::read_to_string(fixture.join("launcher-settings.rejected.json")).unwrap(),
            damaged
        );
        save_preferences(&fixture.0, chosen.clone()).unwrap();
        assert_eq!(load_preferences(&fixture.0).unwrap(), chosen);
    }
}

#[test]
fn removed_installations_recover_their_identity() {
    let fixture = Fixture::new();
    let root = fixture.join("data");
    let library = Library::new(&root);
    let first = fixture.exe("first.exe");
    let second = fixture.exe("second.exe");
    let removed = library.import(&first).unwrap().imported.remove(0);
    let kept = library.import(&second).unwrap().imported.remove(0);
    let profile = TitleProfile {
        cache_mode: Some(CacheMode::Off),
        session_timeout_ms: None,
    };
    let profiles = TitleProfiles::new(&root);
    profiles.save(removed.id, profile.clone()).unwrap();
    let remaining = library.remove(removed.id).unwrap();
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].id, kept.id);
    assert!(library.get(removed.id).is_err());
    assert!(library.remove(removed.id).is_err());
    assert!(first.is_file());
    let titles = library.removed_titles().unwrap();
    assert_eq!(titles.len(), 1);
    assert_eq!(titles[0].id, removed.id);
    assert_eq!(titles[0].title, removed.title);
    assert_eq!(titles[0].executable_path, removed.executable_path);
    assert!(titles[0].available);
    let restored = Library::new(&root).import(&first).unwrap();
    assert_eq!(restored.added, 1);
    assert_eq!(restored.imported[0].id, removed.id);
    assert_eq!(restored.imported[0].imported_at, removed.imported_at);
    assert_eq!(profiles.get(removed.id).unwrap(), profile);
    assert!(library.removed_titles().unwrap().is_empty());
    let document = fixture.join("data/launcher-removed.json");
    fs::write(&document, format!(r#"{{"schemaVersion":1,"installations":[{{"id":"{}","executablePath":"Z:\\gone\\Older Title.exe","importedAt":""}}]}}"#, uuid(77))).unwrap();
    let titles = library.removed_titles().unwrap();
    assert_eq!(titles[0].title, "Older Title");
    assert!(!titles[0].available);
    let unsupported = r#"{"schemaVersion":2,"installations":[]}"#;
    fs::write(&document, unsupported).unwrap();
    assert!(library.remove(kept.id).is_err());
    assert_eq!(library.list().unwrap().len(), 2);
    assert_eq!(fs::read_to_string(&document).unwrap(), unsupported);
}

#[test]
fn control_presets_are_shared_between_titles() {
    let fixture = Fixture::new();
    let root = fixture.join("data");
    let library = Library::new(&root);
    let first = library
        .import(&fixture.exe("first.exe"))
        .unwrap()
        .imported
        .remove(0)
        .id;
    let second = library
        .import(&fixture.exe("second.exe"))
        .unwrap()
        .imported
        .remove(0)
        .id;
    let store = Presets::<ControlSettings>::new(&root);
    let initial = store.apply(PresetAction::List).unwrap();
    assert!(!fixture.join("data/launcher-control-presets.json").exists());
    assert_eq!(initial.default_preset, BASE_PRESET);
    assert_eq!(initial.for_installation(first), ControlSettings::default());

    let mut racing = ControlSettings::default();
    racing.buttons.insert(PadButton::A, Some(PadButton::X));
    racing.buttons.insert(PadButton::X, Some(PadButton::A));
    racing
        .keys
        .insert(KeyTarget::MoveUp, Some("ArrowUp".into()));
    racing.keys.insert(KeyTarget::Up, None);
    racing.left_stick.curve = StickCurve::Precise;
    racing.left_stick.dead_zone = 4;
    racing.vibration.triggers = 40;
    let create = |name: &str| PresetAction::Create {
        name: name.into(),
        settings: Some(racing.clone()),
    };
    let state = store.apply(create("  Racing ")).unwrap();
    let id = state.presets[1].id;
    assert_eq!(state.presets[1].name, "Racing");
    let state = store.apply(create("racing")).unwrap();
    let copy = state.presets[2].id;
    assert_eq!(state.presets[2].name, "racing 2");
    assert!(
        store
            .apply(PresetAction::Rename {
                id: copy,
                name: "RACING".into()
            })
            .is_err()
    );
    assert!(store.apply(create(" ")).is_err());
    assert!(store.apply(create(&"n".repeat(41))).is_err());

    store
        .apply(PresetAction::Assign {
            installation: first,
            id: Some(id),
        })
        .unwrap();
    let state = Presets::<ControlSettings>::new(&root).load().unwrap();
    assert_eq!(state.for_installation(first), racing);
    assert_eq!(state.for_installation(second), ControlSettings::default());

    let mut invalid = racing.clone();
    invalid.right_stick.dead_zone = 90;
    assert!(
        store
            .apply(PresetAction::Update {
                id,
                settings: invalid
            })
            .is_err()
    );
    let mut invalid = racing.clone();
    invalid.keys.insert(KeyTarget::A, Some("Key A".into()));
    assert!(
        store
            .apply(PresetAction::Update {
                id,
                settings: invalid
            })
            .is_err()
    );
    assert_eq!(store.load().unwrap(), state);

    assert!(
        store
            .apply(PresetAction::Remove { id: BASE_PRESET })
            .is_err()
    );
    assert!(
        store
            .apply(PresetAction::Rename {
                id: BASE_PRESET,
                name: "Mine".into()
            })
            .is_err()
    );
    store.apply(PresetAction::SetDefault { id }).unwrap();
    assert_eq!(store.load().unwrap().for_installation(second), racing);
    let state = store.apply(PresetAction::Remove { id }).unwrap();
    assert_eq!(state.default_preset, BASE_PRESET);
    assert!(state.assignments.is_empty());
    assert!(
        store
            .apply(PresetAction::Assign {
                installation: first,
                id: Some(id)
            })
            .is_err()
    );
}

#[test]
fn presets_travel_as_files() {
    let fixture = Fixture::new();
    let source = Presets::<ControlSettings>::new(fixture.join("source"));
    let mut settings = ControlSettings::default();
    settings.mouse.sensitivity = 180;
    let state = source
        .apply(PresetAction::Create {
            name: "Shooter".into(),
            settings: Some(settings.clone()),
        })
        .unwrap();
    let file = fixture.join("shooter.json");
    source.export(state.presets[1].id, &file).unwrap();
    assert!(
        source
            .export(state.presets[1].id, &fixture.join("missing/file.json"))
            .is_err()
    );

    let target = Presets::<ControlSettings>::new(fixture.join("target"));
    target.import(&file).unwrap();
    let state = target.import(&file).unwrap();
    assert_eq!(state.presets[1].name, "Shooter");
    assert_eq!(state.presets[2].name, "Shooter 2");
    assert_ne!(state.presets[1].id, state.presets[2].id);
    assert_eq!(state.presets[2].settings, settings);
    assert!(
        Presets::<TitleProfile>::new(fixture.join("target"))
            .import(&file)
            .is_err()
    );

    let partial = fixture.join("partial.json");
    fs::write(&partial, r#"{"format":"sxng-control-preset","version":1,"name":"Partial","settings":{"swapSticks":true}}"#).unwrap();
    let state = target.import(&partial).unwrap();
    let imported = &state.presets.last().unwrap().settings;
    assert!(imported.swap_sticks);
    assert_eq!(imported.left_stick, ControlSettings::default().left_stick);

    let before = target.load().unwrap();
    for content in [
        r#"{"format":"sxng-control-preset","version":2,"name":"Newer","settings":{}}"#.to_owned(),
        r#"{"format":"sxng-control-preset","version":1,"name":"Extra","settings":{"unknown":1}}"#.to_owned(),
        r#"{"format":"sxng-control-preset","version":1,"name":"Range","settings":{"mouse":{"sensitivity":9000}}}"#.to_owned(),
        "not json".to_owned(),
        " ".repeat(65 * 1024),
    ] {
        let rejected = fixture.join("rejected.json");
        fs::write(&rejected, content).unwrap();
        assert!(target.import(&rejected).is_err());
    }
    assert_eq!(target.load().unwrap(), before);
}

#[test]
fn launch_profiles_combine_title_and_engine_presets() {
    let fixture = Fixture::new();
    let root = fixture.join("data");
    let game = Library::new(&root)
        .import(&fixture.exe("first.exe"))
        .unwrap()
        .imported
        .remove(0)
        .id;
    let presets = Presets::<TitleProfile>::new(&root);
    let profile = |cache_mode, session_timeout_ms| TitleProfile {
        cache_mode,
        session_timeout_ms,
    };
    assert_eq!(launch_profile(&root, game).unwrap(), profile(None, Some(0)));
    presets
        .apply(PresetAction::Update {
            id: BASE_PRESET,
            settings: profile(None, Some(90_000)),
        })
        .unwrap();
    assert_eq!(
        launch_profile(&root, game).unwrap(),
        profile(None, Some(90_000))
    );
    let state = presets
        .apply(PresetAction::Create {
            name: "Long".into(),
            settings: Some(profile(Some(CacheMode::ReadOnly), Some(300_000))),
        })
        .unwrap();
    presets
        .apply(PresetAction::Assign {
            installation: game,
            id: Some(state.presets[1].id),
        })
        .unwrap();
    TitleProfiles::new(&root)
        .save(game, profile(Some(CacheMode::Off), None))
        .unwrap();
    assert_eq!(
        launch_profile(&root, game).unwrap(),
        profile(Some(CacheMode::Off), Some(300_000))
    );
    TitleProfiles::new(&root)
        .save(game, profile(None, Some(0)))
        .unwrap();
    assert_eq!(
        launch_profile(&root, game).unwrap(),
        profile(Some(CacheMode::ReadOnly), Some(0))
    );
    assert!(
        presets
            .apply(PresetAction::Update {
                id: BASE_PRESET,
                settings: profile(None, Some(1))
            })
            .is_err()
    );

    let document = fixture.join("data/launcher-engine-presets.json");
    let unsupported = r#"{"schemaVersion":9,"defaultPreset":"00000000-0000-0000-0000-000000000001","presets":[],"assignments":{}}"#;
    fs::write(&document, unsupported).unwrap();
    assert!(launch_profile(&root, game).is_err());
    assert!(
        presets
            .apply(PresetAction::Remove { id: BASE_PRESET })
            .is_err()
    );
    assert_eq!(fs::read_to_string(&document).unwrap(), unsupported);
}

#[test]
fn library_folders_find_new_titles_only() {
    let fixture = Fixture::new();
    let root = fixture.join("data");
    let shelf = fixture.join("shelf");
    let library = Library::new(&root);
    let store = FolderStore::new(&root);
    for title in ["one", "two"] {
        fixture.exe(&format!("shelf/{title}/bin/synthetic.exe"));
        manifest(&shelf.join(title), title);
    }
    assert!(store.add(&fixture.join("absent")).is_err());
    store.add(&shelf).unwrap();
    assert_eq!(store.add(&shelf).unwrap().folders.len(), 1);
    assert!(!store.load().unwrap().scan_on_start);
    assert!(store.set_scan_on_start(true).unwrap().scan_on_start);
    let scan = store.scan().unwrap();
    assert_eq!(scan.library.added, 2);
    assert!(scan.missing.is_empty());

    library.remove(scan.library.games[0].id).unwrap();
    fixture.exe("shelf/three/bin/synthetic.exe");
    manifest(&shelf.join("three"), "three");
    let scan = store.scan().unwrap();
    assert_eq!(scan.library.added, 1);
    assert_eq!(library.list().unwrap().len(), 2);

    fs::rename(&shelf, fixture.join("moved")).unwrap();
    let scan = store.scan().unwrap();
    assert_eq!(scan.library.added, 0);
    assert_eq!(scan.missing.len(), 1);
    assert_eq!(library.list().unwrap().len(), 2);
    assert!(store.remove(&shelf).unwrap().folders.is_empty());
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
fn sessions_receive_the_control_preset_of_their_title() {
    let fixture = Fixture::new();
    let root = fixture.join("data");
    let runner = Runner::new(PathBuf::from(env::var_os("SXNG_TEST_RUNNER").unwrap()));
    let supervisor = SessionSupervisor::new(root.clone(), runner).unwrap();
    let library = Library::new(&root);
    let import = |name: &str| {
        library
            .import(&fixture.exe(name))
            .unwrap()
            .imported
            .remove(0)
    };
    let (assigned, other) = (import("assigned.exe"), import("other.exe"));
    let store = Presets::<ControlSettings>::new(&root);
    let mut settings = ControlSettings::default();
    settings.mouse.sensitivity = 250;
    settings.keys.insert(KeyTarget::A, Some("Enter".into()));
    let state = store
        .apply(PresetAction::Create {
            name: "Precise".into(),
            settings: Some(settings),
        })
        .unwrap();
    store
        .apply(PresetAction::Assign {
            installation: assigned.id,
            id: Some(state.presets[1].id),
        })
        .unwrap();
    for (game, sensitivity, key) in [(&assigned, 250, "Enter"), (&other, 100, "Space")] {
        let session = supervisor.start(game.clone()).unwrap();
        assert_eq!(
            terminal(&supervisor, session.id).phase,
            SessionPhase::Completed
        );
        let received = fs::read_to_string(root.join("received-profile.json")).unwrap();
        for expected in [
            r#""schemaVersion":1"#.to_string(),
            format!(r#""sensitivity":{sensitivity}"#),
            format!(r#""a":"{key}""#),
        ] {
            assert!(received.contains(&expected), "{expected} in {received}");
        }
    }
    let document = root.join("launcher-control-presets.json");
    let unsupported = r#"{"schemaVersion":9}"#;
    fs::write(&document, unsupported).unwrap();
    assert!(supervisor.start(assigned).is_err());
    assert_eq!(fs::read_to_string(&document).unwrap(), unsupported);
    assert_eq!(supervisor.snapshot().len(), 2);
}

fn uuid(value: u32) -> String {
    format!("00000000-0000-4000-8000-{value:012}")
}

fn installed(fixture: &Fixture, name: &str) -> (PathBuf, GameInstallation, PathBuf) {
    let root = fixture.join("data");
    let game = Library::new(&root)
        .import(&fixture.exe(name))
        .unwrap()
        .imported
        .remove(0);
    let space = installation_directory(&root, game.id);
    for area in ["saves", "cache", "logs"] {
        fs::create_dir_all(space.join(area)).unwrap();
    }
    fs::write(space.join("session.lock"), "").unwrap();
    (root, game, space)
}

fn hold(space: &Path) -> fs::File {
    use std::os::windows::fs::OpenOptionsExt;
    fs::OpenOptions::new()
        .read(true)
        .write(true)
        .share_mode(0)
        .open(space.join("session.lock"))
        .unwrap()
}

fn link(path: &Path, target: &Path) {
    let status = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .args([path, target].map(|path| path.components().collect::<PathBuf>()))
        .stdout(std::process::Stdio::null())
        .status()
        .unwrap();
    assert!(status.success());
}

#[test]
fn storage_is_measured_and_cleared_by_installation() {
    let fixture = Fixture::new();
    let (root, game, space) = installed(&fixture, "stored.exe");
    fs::create_dir_all(space.join("cache/shaders")).unwrap();
    fs::write(space.join("cache/shaders/one.bin"), [0; 700]).unwrap();
    fs::write(space.join("cache/two.bin"), [0; 300]).unwrap();
    fs::write(space.join("logs/session.log"), [0; 40]).unwrap();
    fs::write(space.join("saves/slot.bin"), [0; 5]).unwrap();
    let outside = fixture.join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("kept.bin"), [0; 9000]).unwrap();
    link(&space.join("cache/linked"), &outside);
    let unknown = root.join("installations").join(uuid(42));
    fs::create_dir_all(unknown.join("cache")).unwrap();
    fs::write(unknown.join("cache/three.bin"), [0; 11]).unwrap();
    fs::create_dir_all(root.join("installations/notes")).unwrap();

    let usage = storage_usage(&root).unwrap();
    assert!(usage.free_bytes.unwrap() <= usage.total_bytes.unwrap());
    assert_eq!(usage.installations.len(), 2);
    let find = |id: &str| {
        storage_usage(&root)
            .unwrap()
            .installations
            .into_iter()
            .find(|entry| entry.id.to_string() == id)
            .unwrap()
    };
    let own = game.id.to_string();
    let entry = find(&own);
    assert_eq!(entry.title.as_deref(), Some(game.title.as_str()));
    assert_eq!((entry.saves, entry.cache, entry.logs), (5, 1000, 40));
    assert!(entry.backups.is_empty());
    assert_eq!(find(&uuid(42)).title, None);

    let session = hold(&space);
    let refused = clear_storage(&root, game.id, StorageArea::Cache).unwrap_err();
    assert_eq!(
        refused.to_string(),
        "The installation has a running session."
    );
    assert_eq!(find(&own).cache, 1000);
    drop(session);
    clear_storage(&root, game.id, StorageArea::Cache).unwrap();
    let entry = find(&own);
    assert_eq!((entry.saves, entry.cache, entry.logs), (5, 0, 40));
    assert!(space.join("cache").is_dir());
    assert!(!space.join("cache/linked").exists());
    assert!(outside.join("kept.bin").is_file());
    clear_storage(&root, game.id, StorageArea::Logs).unwrap();
    assert_eq!(find(&own).logs, 0);
    assert_eq!(find(&uuid(42)).cache, 11);
    clear_storage(&root, uuid(99).parse().unwrap(), StorageArea::Cache).unwrap();
    assert!(!root.join("installations").join(uuid(99)).exists());

    fs::remove_dir(space.join("logs")).unwrap();
    link(&space.join("logs"), &outside);
    assert_eq!(find(&own).logs, 0);
    assert!(clear_storage(&root, game.id, StorageArea::Logs).is_err());
    assert!(outside.join("kept.bin").is_file());

    Library::new(&root).remove(game.id).unwrap();
    assert_eq!(find(&own).title.as_deref(), Some(game.title.as_str()));
}

#[test]
fn save_copies_restore_earlier_states() {
    let fixture = Fixture::new();
    let (root, game, space) = installed(&fixture, "copied.exe");
    let backups = Backups::new(&root, game.id);
    let slot = space.join("saves/profile/slot.bin");
    let folder = root.join("backups").join(game.id.to_string());
    assert_eq!(
        backups.create().unwrap_err().to_string(),
        "There are no saves to copy."
    );
    backups.protect().unwrap();
    assert!(backups.list().unwrap().is_empty());

    fs::create_dir_all(space.join("saves/empty")).unwrap();
    fs::create_dir_all(slot.parent().unwrap()).unwrap();
    fs::write(&slot, "first").unwrap();
    let first = backups.create().unwrap();
    assert_eq!((first.automatic, first.files, first.bytes), (false, 1, 5));
    backups.protect().unwrap();
    assert_eq!(backups.list().unwrap(), std::slice::from_ref(&first));

    fs::write(&slot, "second state").unwrap();
    fs::write(space.join("saves/extra.bin"), "x").unwrap();
    let session = hold(&space);
    for refused in [
        backups.create().map(|_| ()),
        backups.protect(),
        backups.restore(first.id),
    ] {
        assert_eq!(
            refused.unwrap_err().to_string(),
            "The installation has a running session."
        );
    }
    drop(session);
    backups.restore(first.id).unwrap();
    assert_eq!(fs::read_to_string(&slot).unwrap(), "first");
    assert!(!space.join("saves/extra.bin").exists());
    assert!(space.join("saves/empty").is_dir());
    assert!(!space.join("saves.restoring").exists());
    assert!(!space.join("saves.replaced").exists());
    let listed = backups.list().unwrap();
    assert_eq!(listed.len(), 2);
    let outside = fixture.join("outside");
    fs::create_dir(&outside).unwrap();
    let odd = folder.join(first.id.to_string()).join("saves");
    fs::rename(&odd, folder.join("moved")).unwrap();
    link(&odd, &outside);
    backups.protect().unwrap();
    assert_eq!(backups.list().unwrap().len(), 3);
    assert!(backups.restore(first.id).is_err());
    fs::remove_dir(&odd).unwrap();
    fs::rename(folder.join("moved"), &odd).unwrap();
    assert!(listed[0].automatic);
    assert_eq!(listed[0].files, 2);
    backups.restore(listed[0].id).unwrap();
    assert_eq!(fs::read_to_string(&slot).unwrap(), "second state");
    assert_eq!(backups.list().unwrap().len(), 3);

    for index in 0..7 {
        fs::write(&slot, "later".repeat(index + 3)).unwrap();
        backups.protect().unwrap();
        thread::sleep(Duration::from_millis(5));
    }
    let listed = backups.list().unwrap();
    assert_eq!(listed.iter().filter(|copy| copy.automatic).count(), 5);
    assert!(listed.contains(&first));
    assert_eq!(listed[0].bytes, 45 + 1);
    assert_eq!(
        storage_usage(&root).unwrap().installations[0].backups,
        listed
    );

    fs::write(
        folder.join(listed[1].id.to_string()).join("backup.json"),
        "{",
    )
    .unwrap();
    fs::create_dir(folder.join("partial")).unwrap();
    assert_eq!(backups.list().unwrap().len(), listed.len() - 1);
    assert_eq!(
        backups.restore(listed[1].id).unwrap_err().to_string(),
        "The copy no longer exists."
    );
    backups.remove(first.id).unwrap();
    assert!(backups.remove(first.id).is_err());
    assert!(!folder.join(first.id.to_string()).exists());

    fs::remove_dir_all(&space).unwrap();
    backups.restore(listed[0].id).unwrap();
    assert_eq!(fs::read_to_string(&slot).unwrap().len(), 45);
    link(&space.join("saves/linked"), &outside);
    assert_eq!(
        backups.create().unwrap_err().to_string(),
        "The saves contain a link."
    );
}

#[test]
fn sessions_copy_the_saves_first_when_asked() {
    let fixture = Fixture::new();
    let (root, game, space) = installed(&fixture, "guarded.exe");
    fs::write(space.join("saves/slot.bin"), "progress").unwrap();
    let runner = Runner::new(PathBuf::from(env::var_os("SXNG_TEST_RUNNER").unwrap()));
    let supervisor = SessionSupervisor::new(root.clone(), runner).unwrap();
    let backups = Backups::new(&root, game.id);
    let play = || {
        let session = supervisor.start(game.clone()).unwrap();
        terminal(&supervisor, session.id)
    };
    assert_eq!(play().phase, SessionPhase::Completed);
    assert!(backups.list().unwrap().is_empty());
    save_preferences(
        &root,
        Preferences {
            backup_before_session: true,
            ..Preferences::default()
        },
    )
    .unwrap();
    for _ in 0..2 {
        assert_eq!(play().phase, SessionPhase::Completed);
        let copies = backups.list().unwrap();
        assert_eq!(copies.len(), 1);
        assert!(copies[0].automatic);
    }
    fs::write(space.join("saves/slot.bin"), "more progress").unwrap();
    fs::remove_file(root.join("received-profile.json")).unwrap();
    let session = hold(&space);
    let refused = play();
    drop(session);
    assert_eq!(refused.phase, SessionPhase::Failed);
    assert!(refused.detail.unwrap().contains(r#""phase":"backup""#));
    assert!(!root.join("received-profile.json").exists());
    assert_eq!(backups.list().unwrap().len(), 1);
}

#[test]
fn busy_data_is_explained() {
    use std::os::windows::fs::OpenOptionsExt;
    let fixture = Fixture::new();
    let gate = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .share_mode(0)
        .open(fixture.join("launcher-settings.lock"))
        .unwrap();
    let refused = save_preferences(&fixture.0, Preferences::default()).unwrap_err();
    assert_eq!(refused.to_string(), "The launcher data is busy.");
    drop(gate);
    save_preferences(&fixture.0, Preferences::default()).unwrap();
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

fn completed_session(id: &str, installation: &str, started: &str, ended: &str) -> String {
    format!(
        r#"{{"id":"{id}","installationId":"{installation}","title":"Synthetic","startedAt":"{started}","endedAt":"{ended}","phase":"completed","detail":null,"guestExitCode":0}}"#
    )
}

#[test]
fn activity_survives_a_cleared_history() {
    let fixture = Fixture::new();
    let root = fixture.join("data");
    fs::create_dir(&root).unwrap();
    let installation = "4bf598c3-d530-412c-a3f0-a54bb5bc8d43";
    fs::write(
        root.join("launcher-sessions.json"),
        format!(
            "[{},{}]",
            completed_session(
                "6a0f6a3e-1d5c-4a53-9f0b-0c1f8a6f0002",
                installation,
                "2026-01-02T10:00:00.000+00:00",
                "2026-01-02T10:30:00.000+00:00"
            ),
            completed_session(
                "6a0f6a3e-1d5c-4a53-9f0b-0c1f8a6f0001",
                installation,
                "2026-01-01T10:00:00.000+00:00",
                "2026-01-01T10:01:30.000+00:00"
            )
        ),
    )
    .unwrap();
    let runner = Runner::new(PathBuf::from(env::var_os("SXNG_TEST_RUNNER").unwrap()));
    let supervisor = SessionSupervisor::new(root.clone(), runner.clone()).unwrap();
    assert_eq!(supervisor.storage_error(), None);
    assert_eq!(supervisor.snapshot().len(), 2);
    let seeded = supervisor.activity();
    let entry = &seeded[&installation.parse().unwrap()];
    assert_eq!(entry.sessions, 2);
    assert_eq!(entry.total_seconds, 1890);
    assert_eq!(entry.last_started_at, "2026-01-02T10:00:00.000+00:00");
    let library = Library::new(&root);
    let game = library
        .import(&fixture.exe("hold.exe"))
        .unwrap()
        .imported
        .remove(0);
    let started = supervisor.start(game.clone()).unwrap();
    assert_eq!(supervisor.active_installation(), Some(game.id));
    assert!(supervisor.clear_history().is_err());
    supervisor.cancel(started.id).unwrap();
    terminal(&supervisor, started.id);
    assert_eq!(supervisor.active_installation(), None);
    assert_eq!(supervisor.activity()[&game.id].sessions, 1);
    supervisor.clear_history().unwrap();
    assert!(supervisor.snapshot().is_empty());
    let totals = supervisor.activity();
    assert_eq!(totals.len(), 2);
    drop(supervisor);
    let reopened = SessionSupervisor::new(root, runner).unwrap();
    assert!(reopened.snapshot().is_empty());
    assert_eq!(reopened.activity(), totals);
}

#[test]
fn system_report_describes_the_host() {
    let fixture = Fixture::new();
    let missing = fixture.join("missing-runner.exe");
    let report = system_info(
        &fixture.join("not-created/data"),
        &Runner::new(missing.clone()),
    );
    assert!(!report.runner.available);
    assert_eq!(report.runner.path, missing);
    assert_eq!(report.runner.modified_at, None);
    assert!(report.logical_processors > 0);
    assert!(report.memory_available_bytes.unwrap() <= report.memory_bytes.unwrap());
    assert!(report.storage_free_bytes.unwrap() <= report.storage_total_bytes.unwrap());
    assert!(report.windows.is_some());
    assert!(!fixture.join("not-created").exists());
    assert!(
        report
            .adapters
            .iter()
            .all(|adapter| !adapter.name.is_empty())
    );
}
