import { Channel, invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";
import type {
  BackupAction,
  Bootstrap,
  Folder,
  FolderScan,
  Game,
  ImportResult,
  Inspection,
  LibraryFolders,
  LibraryState,
  EffectiveProfile,
  TitleProfile,
  Preferences,
  PresetAction,
  PresetKind,
  PresetState,
  RemovedTitle,
  Session,
  Sessions,
  StorageArea,
  StorageUsage,
  SystemInfo,
} from "./types";

export const api = {
  bootstrap: () => invoke<Bootstrap>("bootstrap"),
  pick: (directory: boolean) =>
    open({
      directory,
      multiple: false,
      ...(directory ? {} : { filters: [{ name: "EXE", extensions: ["exe"] }] }),
    }),
  import: (path: string) => invoke<ImportResult>("import_games", { path }),
  folders: (
    action:
      | { type: "list" }
      | { type: "remove"; path: string }
      | { type: "scanOnStart"; enabled: boolean },
  ) => invoke<LibraryFolders>("library_folders", { action }),
  scanFolders: () => invoke<FolderScan>("scan_folders"),
  presets: <T>(kind: PresetKind, action: PresetAction<T>) =>
    invoke<PresetState<T>>("presets", { kind, action }),
  exportPreset: (kind: PresetKind, id: string) =>
    invoke<boolean>("export_preset", { kind, id }),
  importPreset: <T>(kind: PresetKind) =>
    invoke<PresetState<T> | null>("import_preset", { kind }),
  library: () => invoke<LibraryState>("library"),
  remove: (id: string) => invoke<Game[]>("remove_game", { id }),
  removed: () => invoke<RemovedTitle[]>("removed_games"),
  storage: () => invoke<StorageUsage>("storage_usage"),
  clearStorage: (area: StorageArea, id?: string) =>
    invoke<StorageUsage>("clear_storage", { area, id: id ?? null }),
  backups: (id: string, action: BackupAction) =>
    invoke<StorageUsage>("backups", { id, action }),
  openFolder: (folder: Folder, id?: string) =>
    invoke<void>("open_folder", { folder, id: id ?? null }),
  system: () => invoke<SystemInfo>("system_info"),
  favorite: (id: string, enabled: boolean) =>
    invoke<Game[]>("favorite", { id, enabled }),
  trust: (id: string, enabled: boolean) =>
    invoke<Game[]>("trust", { id, enabled }),
  artwork: (id: string, landscape = false) =>
    invoke<string | null>("artwork", { id, landscape }),
  inspect: (id: string) => invoke<Inspection>("inspect_game", { id }),
  profile: (id: string) => invoke<TitleProfile>("title_profile", { id }),
  saveProfile: (id: string, profile: TitleProfile) =>
    invoke<TitleProfile>("save_title_profile", { id, profile }),
  resolveProfile: (id: string) =>
    invoke<EffectiveProfile>("resolve_title_profile", { id }),
  start: (
    id: string,
    confirmed: boolean,
    onUpdate: (session: Session) => void,
  ) => {
    const updates = new Channel<Session>();
    updates.onmessage = onUpdate;
    return invoke<Session>("start_session", { id, confirmed, updates });
  },
  cancel: (id: string) => invoke<void>("cancel_session", { id }),
  sessions: () => invoke<Sessions>("sessions"),
  clearHistory: () => invoke<Sessions>("clear_history"),
  preferences: (preferences: Preferences) =>
    invoke<Preferences>("set_preferences", { preferences }),
  project: () => invoke<void>("open_project"),
};
