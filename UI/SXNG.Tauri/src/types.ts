export interface Game {
  Id: string;
  Title: string;
  ExecutablePath: string;
  TitleId: string | null;
  Version: string | null;
  ArtworkPath: string | null;
  ImportedAt: string;
  IsFavorite: boolean;
  Artwork: { TilePath: string | null; LandscapePath: string | null } | null;
}
export interface Preferences {
  Language: "es" | "en";
  UseGlass: boolean;
  Animations: boolean;
  StartupPage: 0 | 1;
  StartMaximized: boolean;
  LibraryView: "grid" | "list";
  LibrarySort: LibrarySort;
  ControllerOnConnect: boolean;
}
export type LibrarySort = "recent" | "title" | "added" | "playtime";
export interface LibraryState {
  games: Game[];
  unavailable: string[];
}
export interface Bootstrap extends LibraryState {
  preferences: Preferences;
  runnerAvailable: boolean;
  version: string;
  dataDirectory: string;
}
export interface ImportResult {
  Games: Game[];
  Imported: Game[];
  Added: number;
  SkippedFolders: number;
}
export interface Inspection {
  schemaVersion: number;
  architecture: string;
  entryPointRva: number;
  sections: unknown[];
  imports: string[];
  hasTls: boolean;
}
export type CacheMode = "readWrite" | "readOnly" | "off";
export interface TitleProfile {
  cacheMode: CacheMode | null;
  sessionTimeoutMs: number | null;
}
export interface EffectiveValue<T> {
  value: T;
  origin: string;
  fallback: string | null;
}
export interface EffectiveProfile {
  cacheMode: EffectiveValue<CacheMode>;
  sessionTimeoutMs: EffectiveValue<number>;
  ignored: string[];
}
export type Phase =
  | "running"
  | "cancelling"
  | "completed"
  | "failed"
  | "cancelled";
export interface Session {
  id: string;
  installationId: string;
  title: string;
  phase: Phase;
  startedAt: string;
  endedAt: string | null;
  guestExitCode: number | null;
  detail: string | null;
  effectiveProfile: EffectiveProfile | null;
}
export interface Activity {
  sessions: number;
  totalSeconds: number;
  lastStartedAt: string;
}
export interface Sessions {
  sessions: Session[];
  activity: Record<string, Activity>;
  storageError: string | null;
}
export interface Adapter {
  name: string;
  dedicatedMemoryBytes: number;
  driverVersion: string | null;
  featureLevel: string | null;
  software: boolean;
}
export interface SystemInfo {
  windows: string | null;
  processor: string | null;
  logicalProcessors: number;
  memoryBytes: number | null;
  memoryAvailableBytes: number | null;
  storageFreeBytes: number | null;
  storageTotalBytes: number | null;
  adapters: Adapter[];
  runner: { available: boolean; path: string; modifiedAt: string | null };
  dataDirectory: string;
}
export type Folder = "installation" | "saves" | "logs" | "data";
export type Section = "home" | "library" | "activity" | "system" | "settings";
export type GameTab = "overview" | "profile" | "executable";
export type Route =
  { page: Section } | { page: "game"; id: string; tab: GameTab };
