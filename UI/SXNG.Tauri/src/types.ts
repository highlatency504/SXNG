export interface Game {
  Id: string;
  Title: string;
  ExecutablePath: string;
  TitleId: string | null;
  Version: string | null;
  ArtworkPath: string | null;
  ImportedAt: string;
  IsFavorite: boolean;
  IsTrusted: boolean;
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
  ButtonPrompts: ButtonPrompts;
  InterfaceScale: number;
  AmbientArtwork: boolean;
  MinimizeOnLaunch: boolean;
  Accent: Accent;
  AmbientIntensity: number;
  CoverSize: CoverSize;
  BackupBeforeSession: boolean;
}
export type Accent =
  "aqua" | "blue" | "violet" | "pink" | "orange" | "lime" | "artwork";
export type CoverSize = "small" | "medium" | "large";
export type ButtonPrompts = "auto" | PadFamily;
export type PadFamily = "xbox" | "playstation" | "nintendo";
export type LibrarySort = "recent" | "title" | "added" | "playtime";
export interface LibraryState {
  games: Game[];
  unavailable: string[];
}
export interface Bootstrap extends LibraryState {
  preferences: Preferences;
  defaultPreferences: Preferences;
  preferencesError: string | null;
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
export interface LibraryFolders {
  scanOnStart: boolean;
  folders: string[];
}
export interface FolderScan {
  library: ImportResult;
  missing: string[];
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
export type PadButton =
  | "a"
  | "b"
  | "x"
  | "y"
  | "leftBumper"
  | "rightBumper"
  | "leftTrigger"
  | "rightTrigger"
  | "view"
  | "menu"
  | "leftStick"
  | "rightStick"
  | "up"
  | "down"
  | "left"
  | "right";
export type KeyTarget =
  PadButton | "moveUp" | "moveDown" | "moveLeft" | "moveRight";
export type StickCurve = "linear" | "precise" | "fast";
export interface StickSettings {
  deadZone: number;
  outerZone: number;
  curve: StickCurve;
  invertX: boolean;
  invertY: boolean;
}
export interface TriggerSettings {
  start: number;
  end: number;
}
export interface ControlSettings {
  buttons: Partial<Record<PadButton, PadButton | null>>;
  swapSticks: boolean;
  leftStick: StickSettings;
  rightStick: StickSettings;
  leftTrigger: TriggerSettings;
  rightTrigger: TriggerSettings;
  vibration: { grips: number; triggers: number };
  keys: Partial<Record<KeyTarget, string | null>>;
  mouse: { sensitivity: number; invertY: boolean };
}
export type PresetKind = "controls" | "engine";
export interface Preset<T> {
  id: string;
  name: string;
  settings: T;
}
export interface PresetState<T> {
  initial: T;
  defaultPreset: string;
  presets: Preset<T>[];
  assignments: Record<string, string>;
}
export type PresetAction<T> =
  | { type: "list" }
  | { type: "create"; name: string; settings: T | null }
  | { type: "update"; id: string; settings: T }
  | { type: "rename"; id: string; name: string }
  | { type: "remove"; id: string }
  | { type: "setDefault"; id: string }
  | { type: "assign"; installation: string; id: string | null };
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
export interface RemovedTitle {
  id: string;
  title: string;
  executablePath: string;
  available: boolean;
}
export interface Backup {
  id: string;
  createdAt: string;
  automatic: boolean;
  files: number;
  bytes: number;
}
export interface InstallationUsage {
  id: string;
  title: string | null;
  saves: number;
  cache: number;
  logs: number;
  backups: Backup[];
}
export interface StorageUsage {
  installations: InstallationUsage[];
  freeBytes: number | null;
  totalBytes: number | null;
}
export type StorageArea = "cache" | "logs";
export type BackupAction =
  | { type: "create" }
  | { type: "restore"; backup: string }
  | { type: "remove"; backup: string };
export type Folder = "installation" | "saves" | "logs" | "backups" | "data";
export type Section = "home" | "library" | "activity" | "system" | "settings";
export type GameTab = "overview" | "profile" | "executable";
export type SettingsSection =
  | "general"
  | "appearance"
  | "library"
  | "storage"
  | "controls"
  | "engine"
  | "shortcuts"
  | "about";
export type Route =
  | { page: Exclude<Section, "settings"> }
  | { page: "settings"; section: SettingsSection }
  | { page: "game"; id: string; tab: GameTab };
