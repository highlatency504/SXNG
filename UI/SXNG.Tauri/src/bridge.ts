import { Channel, invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";
import type {
  Bootstrap,
  Folder,
  Game,
  ImportResult,
  Inspection,
  LibraryState,
  EffectiveProfile,
  TitleProfile,
  Preferences,
  Session,
  Sessions,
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
  library: () => invoke<LibraryState>("library"),
  remove: (id: string) => invoke<Game[]>("remove_game", { id }),
  openFolder: (folder: Folder, id?: string) =>
    invoke<void>("open_folder", { folder, id: id ?? null }),
  system: () => invoke<SystemInfo>("system_info"),
  favorite: (id: string, enabled: boolean) =>
    invoke<Game[]>("favorite", { id, enabled }),
  artwork: (id: string, landscape = false) =>
    invoke<string | null>("artwork", { id, landscape }),
  inspect: (id: string) => invoke<Inspection>("inspect_game", { id }),
  profile: (id: string) => invoke<TitleProfile>("title_profile", { id }),
  saveProfile: (id: string, profile: TitleProfile) =>
    invoke<TitleProfile>("save_title_profile", { id, profile }),
  resolveProfile: (id: string) =>
    invoke<EffectiveProfile>("resolve_title_profile", { id }),
  start: (id: string, onUpdate: (session: Session) => void) => {
    const updates = new Channel<Session>();
    updates.onmessage = onUpdate;
    return invoke<Session>("start_session", { id, confirmed: true, updates });
  },
  cancel: (id: string) => invoke<void>("cancel_session", { id }),
  sessions: () => invoke<Sessions>("sessions"),
  clearHistory: () => invoke<Sessions>("clear_history"),
  preferences: (preferences: Preferences) =>
    invoke<Preferences>("set_preferences", { preferences }),
  project: () => invoke<void>("open_project"),
};
