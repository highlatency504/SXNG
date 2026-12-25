#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    path::{Path, PathBuf},
    sync::{Arc, mpsc},
};
use sxng_launcher_core::{
    Activities, Backups, ControlSettings, EffectiveProfile, FolderScan, FolderStore,
    GameInstallation, ImportResult, Inspection, Library, LibraryFolders, Preferences, PresetAction,
    PresetSettings, PresetState, Presets, RemovedTitle, Runner, Session, SessionSupervisor,
    StorageArea, StorageUsage, SystemInfo, TitleProfile, TitleProfiles,
    clear_storage as clear_area, data_directory, has_isolated_data, installation_directory,
    launch_profile, load_preferences, recover_preferences, save_preferences,
    storage_usage as measure_storage, system_info as host_information,
};
use tauri::{Manager, State, ipc::Channel};
use tauri_plugin_dialog::{DialogExt, FileDialogBuilder};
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
    unavailable: Vec<Uuid>,
    preferences: Preferences,
    default_preferences: Preferences,
    preferences_error: Option<String>,
    runner_available: bool,
    version: &'static str,
    data_directory: PathBuf,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct LibraryState {
    games: Vec<GameInstallation>,
    unavailable: Vec<Uuid>,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Folder {
    Installation,
    Saves,
    Logs,
    Backups,
    Data,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Sessions {
    sessions: Vec<Session>,
    activity: Activities,
    storage_error: Option<String>,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
enum PresetKind {
    Controls,
    Engine,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", tag = "type")]
enum BackupAction {
    Create,
    Restore { backup: Uuid },
    Remove { backup: Uuid },
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", tag = "type")]
enum FolderAction {
    List,
    Remove { path: PathBuf },
    ScanOnStart { enabled: bool },
}

fn error(message: impl std::fmt::Display) -> String {
    message.to_string()
}

#[tauri::command]
async fn bootstrap(state: State<'_, Launcher>) -> Result<Bootstrap, String> {
    let root = state.root.clone();
    let runner = state.runner.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let library = library_state(&root)?;
        let (preferences, preferences_error) = recover_preferences(&root);
        Ok(Bootstrap {
            games: library.games,
            unavailable: library.unavailable,
            preferences,
            default_preferences: Preferences::default(),
            preferences_error,
            runner_available: runner.available(),
            version: env!("CARGO_PKG_VERSION"),
            data_directory: root,
        })
    })
    .await
    .map_err(error)?
}

fn library_state(root: &Path) -> Result<LibraryState, String> {
    let games = Library::new(root).list().map_err(error)?;
    let unavailable = games
        .iter()
        .filter(|game| !game.executable_path.is_file())
        .map(|game| game.id)
        .collect();
    Ok(LibraryState { games, unavailable })
}

#[tauri::command]
async fn library(state: State<'_, Launcher>) -> Result<LibraryState, String> {
    let root = state.root.clone();
    tauri::async_runtime::spawn_blocking(move || library_state(&root))
        .await
        .map_err(error)?
}

#[tauri::command]
async fn remove_game(
    id: Uuid,
    state: State<'_, Launcher>,
) -> Result<Vec<GameInstallation>, String> {
    let root = state.root.clone();
    let sessions = state.sessions.clone();
    tauri::async_runtime::spawn_blocking(move || {
        if sessions.active_installation() == Some(id) {
            return Err("The installation has a running session.".into());
        }
        Library::new(root).remove(id).map_err(error)
    })
    .await
    .map_err(error)?
}

#[tauri::command]
async fn removed_games(state: State<'_, Launcher>) -> Result<Vec<RemovedTitle>, String> {
    let library = Library::new(&state.root);
    tauri::async_runtime::spawn_blocking(move || library.removed_titles().map_err(error))
        .await
        .map_err(error)?
}

#[tauri::command]
async fn storage_usage(state: State<'_, Launcher>) -> Result<StorageUsage, String> {
    let root = state.root.clone();
    tauri::async_runtime::spawn_blocking(move || measure_storage(&root).map_err(error))
        .await
        .map_err(error)?
}

#[tauri::command]
async fn clear_storage(
    area: StorageArea,
    id: Option<Uuid>,
    state: State<'_, Launcher>,
) -> Result<StorageUsage, String> {
    let root = state.root.clone();
    let active = state.sessions.active_installation();
    tauri::async_runtime::spawn_blocking(move || {
        let targets = match id {
            Some(id) => vec![id],
            None => measure_storage(&root)
                .map_err(error)?
                .installations
                .into_iter()
                .map(|usage| usage.id)
                .filter(|id| Some(*id) != active)
                .collect(),
        };
        for target in targets {
            clear_area(&root, target, area).map_err(error)?;
        }
        measure_storage(&root).map_err(error)
    })
    .await
    .map_err(error)?
}

#[tauri::command]
async fn backups(
    id: Uuid,
    action: BackupAction,
    state: State<'_, Launcher>,
) -> Result<StorageUsage, String> {
    let root = state.root.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let backups = Backups::new(&root, id);
        match action {
            BackupAction::Create => backups.create().map(|_| ()),
            BackupAction::Restore { backup } => backups.restore(backup),
            BackupAction::Remove { backup } => backups.remove(backup),
        }
        .map_err(error)?;
        measure_storage(&root).map_err(error)
    })
    .await
    .map_err(error)?
}

#[tauri::command]
async fn open_folder(
    folder: Folder,
    id: Option<Uuid>,
    app: tauri::AppHandle,
    state: State<'_, Launcher>,
) -> Result<(), String> {
    let root = state.root.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let installation = || id.ok_or_else(|| "An installation is required.".to_owned());
        let path = match folder {
            Folder::Installation => {
                let game = Library::new(&root).get(installation()?).map_err(error)?;
                return app
                    .opener()
                    .reveal_item_in_dir(game.executable_path)
                    .map_err(error);
            }
            Folder::Saves => installation_directory(&root, installation()?).join("saves"),
            Folder::Logs => installation_directory(&root, installation()?).join("logs"),
            Folder::Backups => Backups::new(&root, installation()?).directory(),
            Folder::Data => root,
        };
        if !path.is_dir() {
            return Err("The folder has not been created yet.".into());
        }
        app.opener()
            .open_path(path.to_string_lossy(), None::<&str>)
            .map_err(error)
    })
    .await
    .map_err(error)?
}

#[tauri::command]
async fn system_info(state: State<'_, Launcher>) -> Result<SystemInfo, String> {
    let root = state.root.clone();
    let runner = state.runner.clone();
    tauri::async_runtime::spawn_blocking(move || host_information(&root, &runner))
        .await
        .map_err(error)
}

#[tauri::command]
async fn import_games(path: PathBuf, state: State<'_, Launcher>) -> Result<ImportResult, String> {
    let root = state.root.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let result = Library::new(&root).import(&path).map_err(error)?;
        if path.is_dir() && !result.imported.is_empty() {
            FolderStore::new(root).add(&path).map_err(error)?;
        }
        Ok(result)
    })
    .await
    .map_err(error)?
}

#[tauri::command]
async fn library_folders(
    action: FolderAction,
    state: State<'_, Launcher>,
) -> Result<LibraryFolders, String> {
    let store = FolderStore::new(&state.root);
    tauri::async_runtime::spawn_blocking(move || {
        match action {
            FolderAction::List => store.load(),
            FolderAction::Remove { path } => store.remove(&path),
            FolderAction::ScanOnStart { enabled } => store.set_scan_on_start(enabled),
        }
        .map_err(error)
    })
    .await
    .map_err(error)?
}

#[tauri::command]
async fn scan_folders(state: State<'_, Launcher>) -> Result<FolderScan, String> {
    let store = FolderStore::new(&state.root);
    tauri::async_runtime::spawn_blocking(move || store.scan().map_err(error))
        .await
        .map_err(error)?
}

fn preset_value<T: PresetSettings>(state: PresetState<T>) -> Result<Value, String> {
    let mut value = serde_json::to_value(state).map_err(error)?;
    value["initial"] = serde_json::to_value(T::default()).map_err(error)?;
    Ok(value)
}

fn apply_preset<T: PresetSettings>(root: &Path, action: Value) -> Result<Value, String> {
    let action: PresetAction<T> = serde_json::from_value(action).map_err(error)?;
    if let PresetAction::Assign { installation, .. } = &action {
        Library::new(root).get(*installation).map_err(error)?;
    }
    preset_value(Presets::<T>::new(root).apply(action).map_err(error)?)
}

fn export_file<T: PresetSettings>(
    root: &Path,
    id: Uuid,
    dialog: FileDialogBuilder<tauri::Wry>,
) -> Result<bool, String> {
    let presets = Presets::<T>::new(root);
    let state = presets.load().map_err(error)?;
    let name: String = state
        .preset(id)
        .ok_or("The preset no longer exists.")?
        .name
        .chars()
        .map(|character| {
            if r#"<>:"/\|?*"#.contains(character) {
                '-'
            } else {
                character
            }
        })
        .collect();
    let Some(path) = dialog
        .set_file_name(format!("{name}.{}.json", T::FORMAT))
        .blocking_save_file()
    else {
        return Ok(false);
    };
    presets
        .export(id, &path.into_path().map_err(error)?)
        .map_err(error)?;
    Ok(true)
}

fn import_file<T: PresetSettings>(
    root: &Path,
    dialog: FileDialogBuilder<tauri::Wry>,
) -> Result<Option<Value>, String> {
    let Some(path) = dialog.blocking_pick_file() else {
        return Ok(None);
    };
    let state = Presets::<T>::new(root)
        .import(&path.into_path().map_err(error)?)
        .map_err(error)?;
    preset_value(state).map(Some)
}

fn preset_dialog(window: &tauri::WebviewWindow) -> FileDialogBuilder<tauri::Wry> {
    window
        .dialog()
        .file()
        .set_parent(window)
        .add_filter("JSON", &["json"])
}

#[tauri::command]
async fn presets(
    kind: PresetKind,
    action: Value,
    state: State<'_, Launcher>,
) -> Result<Value, String> {
    let root = state.root.clone();
    tauri::async_runtime::spawn_blocking(move || match kind {
        PresetKind::Controls => apply_preset::<ControlSettings>(&root, action),
        PresetKind::Engine => apply_preset::<TitleProfile>(&root, action),
    })
    .await
    .map_err(error)?
}

#[tauri::command]
async fn export_preset(
    kind: PresetKind,
    id: Uuid,
    window: tauri::WebviewWindow,
    state: State<'_, Launcher>,
) -> Result<bool, String> {
    let root = state.root.clone();
    let dialog = preset_dialog(&window);
    tauri::async_runtime::spawn_blocking(move || match kind {
        PresetKind::Controls => export_file::<ControlSettings>(&root, id, dialog),
        PresetKind::Engine => export_file::<TitleProfile>(&root, id, dialog),
    })
    .await
    .map_err(error)?
}

#[tauri::command]
async fn import_preset(
    kind: PresetKind,
    window: tauri::WebviewWindow,
    state: State<'_, Launcher>,
) -> Result<Option<Value>, String> {
    let root = state.root.clone();
    let dialog = preset_dialog(&window);
    tauri::async_runtime::spawn_blocking(move || match kind {
        PresetKind::Controls => import_file::<ControlSettings>(&root, dialog),
        PresetKind::Engine => import_file::<TitleProfile>(&root, dialog),
    })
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
async fn trust(
    id: Uuid,
    enabled: bool,
    state: State<'_, Launcher>,
) -> Result<Vec<GameInstallation>, String> {
    let root = state.root.clone();
    tauri::async_runtime::spawn_blocking(move || {
        Library::new(root).set_trusted(id, enabled).map_err(error)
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
        let profile = launch_profile(&root, id).map_err(error)?;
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
    let root = state.root.clone();
    let sessions = state.sessions.clone();
    let (sender, receiver) = mpsc::channel();
    let started = tauri::async_runtime::spawn_blocking(move || {
        let game = Library::new(root).get(id).map_err(error)?;
        if !(confirmed || game.is_trusted) {
            return Err(
                "Explicit confirmation is required to run trusted local software.".to_owned(),
            );
        }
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

fn session_state(supervisor: &SessionSupervisor) -> Sessions {
    Sessions {
        sessions: supervisor.snapshot(),
        activity: supervisor.activity(),
        storage_error: supervisor.storage_error(),
    }
}

#[tauri::command]
fn sessions(state: State<'_, Launcher>) -> Sessions {
    session_state(&state.sessions)
}

#[tauri::command]
async fn clear_history(state: State<'_, Launcher>) -> Result<Sessions, String> {
    let supervisor = state.sessions.clone();
    tauri::async_runtime::spawn_blocking(move || {
        supervisor.clear_history().map_err(error)?;
        Ok(session_state(&supervisor))
    })
    .await
    .map_err(error)?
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

fn show_window(app: &tauri::AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

fn main() {
    let mut builder = tauri::Builder::default();
    if !has_isolated_data() {
        builder = builder.plugin(tauri_plugin_single_instance::init(|app, _, _| {
            show_window(app);
        }));
    }
    let app = builder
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
            library,
            import_games,
            library_folders,
            scan_folders,
            presets,
            export_preset,
            import_preset,
            remove_game,
            removed_games,
            storage_usage,
            clear_storage,
            backups,
            open_folder,
            system_info,
            favorite,
            trust,
            artwork,
            inspect_game,
            title_profile,
            save_title_profile,
            resolve_title_profile,
            start_session,
            cancel_session,
            sessions,
            clear_history,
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
