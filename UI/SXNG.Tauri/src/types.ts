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
}
export interface Bootstrap {
  games: Game[];
  preferences: Preferences;
  runnerAvailable: boolean;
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
export interface Sessions {
  sessions: Session[];
  storageError: string | null;
}
export type Page =
  | "home"
  | "library"
  | "titleProfile"
  | "compatibility"
  | "sessions"
  | "settings";
