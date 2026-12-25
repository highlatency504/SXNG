import { api } from "./bridge";
import { failure } from "./failure";
import { describe } from "./messages";
import type { IconName } from "./icons";
import { SETTINGS, type SettingId } from "./settings";
import { host } from "./window";
import type {
  Activity,
  Game,
  GameTab,
  LibraryFolders,
  LibrarySort,
  Preferences,
  Route,
  Section,
  Session,
  SettingsSection,
  Folder,
} from "./types";

export interface Toast {
  id: number;
  tone: "info" | "success" | "error";
  text: string;
  detail?: string;
  action?: { label: string; run: () => void };
}
export interface Confirmation {
  title: string;
  body: string;
  confirm: string;
  danger?: boolean;
  run: () => void;
}

export interface MenuItem {
  label: string;
  icon: IconName;
  run: () => void;
  disabled?: boolean;
  danger?: boolean;
}

const MAX_TOASTS = 4;
const HISTORY_DEPTH = 40;
const INITIAL: Preferences = {
  Language: "es",
  UseGlass: true,
  Animations: true,
  StartupPage: 0,
  StartMaximized: false,
  LibraryView: "grid",
  LibrarySort: "recent",
  ControllerOnConnect: false,
  ButtonPrompts: "auto",
  InterfaceScale: 100,
  AmbientArtwork: true,
  MinimizeOnLaunch: false,
  Accent: "aqua",
  AmbientIntensity: 100,
  CoverSize: "medium",
  BackupBeforeSession: false,
};

class Launcher {
  preferences = $state.raw(INITIAL);
  defaults = $state.raw(INITIAL);
  spotlight = $state<SettingId | null>(null);
  games = $state.raw<Game[]>([]);
  unavailable = $state.raw<ReadonlySet<string>>(new Set());
  folders = $state.raw<LibraryFolders>({ scanOnStart: false, folders: [] });
  sessions = $state.raw<Session[]>([]);
  activity = $state.raw<Record<string, Activity>>({});
  highlighted = $state<string | null>(null);
  route = $state.raw<Route>({ page: "home" });
  back = $state.raw<Route[]>([]);
  runner = $state(false);
  version = $state("");
  dataDirectory = $state("");
  ready = $state(false);
  failure = $state("");
  storageError = $state<string | null>(null);
  busy = $state(false);
  controller = $state(false);
  palette = $state(false);
  space = $state<string | null>(null);
  launching = $state.raw<Game | null>(null);
  confirmation = $state.raw<Confirmation | null>(null);
  menu = $state.raw<{ x: number; y: number; items: MenuItem[] } | null>(null);
  toasts = $state.raw<Toast[]>([]);
  now = $state(Date.now());

  active = $derived(this.sessions.find((session) => !session.endedAt));
  finished = $derived(this.sessions.filter((session) => session.endedAt));
  favorites = $derived(this.games.filter((game) => game.IsFavorite));
  recent = $derived(this.sorted("recent").filter((game) => this.played(game)));
  current = $derived.by(() => {
    const route = this.route;
    return route.page === "game"
      ? this.games.find((game) => game.Id === route.id)
      : undefined;
  });

  featured = $derived(
    this.games.find((game) => game.Id === this.highlighted) ??
      this.sorted("recent")[0],
  );
  stage = $derived(
    this.route.page === "home"
      ? this.featured
      : this.route.page === "game"
        ? this.current
        : undefined,
  );

  #sequence = 0;
  #refresh = 0;
  #artwork = new Map<string, Promise<string | null>>();
  #stored = INITIAL;
  #saving = false;
  #unsaved = false;

  t = (es: string, en: string) =>
    this.preferences.Language === "es" ? es : en;

  played(game: Game) {
    return this.activity[game.Id]?.lastStartedAt;
  }

  sorted(order: LibrarySort) {
    const title = (first: Game, second: Game) =>
      first.Title.localeCompare(second.Title, this.preferences.Language, {
        numeric: true,
        sensitivity: "base",
      });
    const time = (value: string | undefined) => (value ? Date.parse(value) : 0);
    return [...this.games].sort((first, second) => {
      const difference =
        order === "title"
          ? 0
          : order === "added"
            ? time(second.ImportedAt) - time(first.ImportedAt)
            : order === "playtime"
              ? (this.activity[second.Id]?.totalSeconds ?? 0) -
                (this.activity[first.Id]?.totalSeconds ?? 0)
              : time(this.played(second)) - time(this.played(first));
      return difference || title(first, second);
    });
  }

  navigate(route: Route) {
    if (JSON.stringify(route) === JSON.stringify(this.route)) return;
    this.back = [...this.back, this.route].slice(-HISTORY_DEPTH);
    this.route = route;
    this.spotlight = null;
  }
  open(page: Section) {
    if (page === "settings") {
      if (this.route.page !== "settings") this.openSettings("general");
    } else this.navigate({ page });
  }
  openSettings(section: SettingsSection) {
    if (this.route.page === "settings") this.showSection(section);
    else this.navigate({ page: "settings", section });
  }
  showSection(section: SettingsSection) {
    if (this.route.page !== "settings") return;
    this.route = { page: "settings", section };
    this.spotlight = null;
  }
  openSetting(id: SettingId) {
    const { section } = SETTINGS[id];
    this.openSettings(section);
    this.spotlight = id;
  }
  openGame(id: string, tab: GameTab = "overview") {
    this.navigate({ page: "game", id, tab });
  }
  showTab(tab: GameTab) {
    if (this.route.page === "game") this.route = { ...this.route, tab };
  }
  goBack() {
    const previous = this.back.at(-1);
    if (previous) {
      this.back = this.back.slice(0, -1);
      this.route = previous;
    } else if (this.route.page !== "home") this.route = { page: "home" };
  }

  toast(toast: Omit<Toast, "id">) {
    const id = ++this.#sequence;
    this.toasts = [...this.toasts, { ...toast, id }].slice(-MAX_TOASTS);
    return id;
  }
  dismiss(id: number) {
    this.toasts = this.toasts.filter((toast) => toast.id !== id);
  }
  describe(reason: unknown) {
    return describe(reason, this.preferences.Language);
  }
  report(reason: unknown, text = this.t("Algo ha fallado", "Something failed")) {
    this.toast({
      tone: "error",
      text,
      detail: this.describe(reason),
    });
  }

  async task(action: () => Promise<void>, failure?: string) {
    if (this.busy) return;
    this.busy = true;
    try {
      await action();
    } catch (reason) {
      this.report(reason, failure);
    } finally {
      this.busy = false;
    }
  }

  async initialize() {
    this.failure = "";
    try {
      const result = await api.bootstrap();
      this.games = result.games;
      this.unavailable = new Set(result.unavailable);
      this.preferences = this.#stored = result.preferences;
      this.defaults = result.defaultPreferences;
      this.runner = result.runnerAvailable;
      this.version = result.version;
      this.dataDirectory = result.dataDirectory;
      if (result.preferences.StartupPage === 1)
        this.route = { page: "library" };
      await this.refreshSessions();
      this.ready = true;
      if (result.preferencesError)
        this.report(
          result.preferencesError,
          this.t(
            "Los ajustes estaban dañados y se han restablecido",
            "The settings were damaged and have been reset",
          ),
        );
      void this.#loadFolders();
    } catch (reason) {
      this.failure = this.describe(reason);
    }
  }

  async #loadFolders() {
    try {
      this.folders = await api.folders({ type: "list" });
      if (this.folders.scanOnStart && this.folders.folders.length)
        await this.scanFolders(true);
    } catch (reason) {
      this.report(reason);
    }
  }
  changeFolders(action: Parameters<typeof api.folders>[0]) {
    return this.task(async () => {
      this.folders = await api.folders(action);
    });
  }
  scanFolders(quiet = false) {
    return this.task(async () => {
      const result = await api.scanFolders();
      const { Added: added } = result.library;
      if (added) this.#artwork.clear();
      const library = await api.library();
      this.games = library.games;
      this.unavailable = new Set(library.unavailable);
      if (quiet && !added) return;
      this.toast({
        tone: result.missing.length ? "info" : "success",
        text: this.#addedText(added),
        detail: result.missing.length
          ? this.t(
              `Carpetas no disponibles: ${result.missing.join(", ")}`,
              `Unavailable folders: ${result.missing.join(", ")}`,
            )
          : undefined,
        action:
          added && this.route.page !== "library"
            ? {
                label: this.t("Ver biblioteca", "View library"),
                run: () => this.open("library"),
              }
            : undefined,
      });
    });
  }
  #addedText(added: number) {
    return added === 0
      ? this.t("La biblioteca ya estaba al día", "Library already up to date")
      : added === 1
        ? this.t("1 título añadido", "1 title added")
        : this.t(`${added} títulos añadidos`, `${added} titles added`);
  }

  async refreshLibrary() {
    if (!this.ready || this.busy) return;
    try {
      const result = await api.library();
      if (this.busy) return;
      this.games = result.games;
      this.unavailable = new Set(result.unavailable);
    } catch (reason) {
      this.report(reason);
    }
  }

  async refreshSessions() {
    const sequence = ++this.#refresh;
    try {
      const result = await api.sessions();
      if (sequence !== this.#refresh) return;
      this.sessions = result.sessions;
      this.activity = result.activity;
      this.storageError = result.storageError;
    } catch (reason) {
      this.storageError = this.describe(reason);
    }
  }

  #update(session: Session) {
    const previous = this.sessions.find((item) => item.id === session.id);
    if (
      previous?.endedAt ||
      (previous?.phase === "cancelling" && session.phase === "running")
    )
      return;
    this.#refresh += 1;
    this.sessions = [
      session,
      ...this.sessions.filter((item) => item.id !== session.id),
    ];
    if (!session.endedAt) return;
    if (this.preferences.MinimizeOnLaunch) void host.restore();
    void this.refreshSessions();
    const failed = session.phase === "failed";
    const deadline = failed && failure(session)?.deadline;
    this.toast({
      tone: failed ? "error" : session.phase === "completed" ? "success" : "info",
      text: failed
        ? this.t(`${session.title} terminó con error`, `${session.title} failed`)
        : session.phase === "completed"
          ? this.t(`${session.title} ha finalizado`, `${session.title} finished`)
          : this.t(`${session.title} cancelada`, `${session.title} cancelled`),
      detail: failed ? this.explain(session) : undefined,
      action: deadline
        ? {
            label: this.t("Cambiar límite", "Change limit"),
            run: () => this.openGame(session.installationId, "profile"),
          }
        : failed
          ? {
              label: this.t("Ver actividad", "View activity"),
              run: () => this.open("activity"),
            }
          : undefined,
    });
  }
  explain(session: Session) {
    const reason = failure(session);
    if (reason?.deadline)
      return this.t(
        "La sesión alcanzó su límite de tiempo.",
        "The session reached its time limit.",
      );
    return reason?.reason ? this.t(...reason.reason) : reason?.message;
  }

  requestLaunch(game: Game) {
    if (!this.canLaunch(game)) return;
    if (game.IsTrusted) this.launch(game);
    else this.launching = game;
  }
  canLaunch(game: Game) {
    return (
      this.runner &&
      !this.active &&
      !this.busy &&
      !this.unavailable.has(game.Id)
    );
  }
  blocked(game: Game) {
    if (!this.runner)
      return this.t("El motor no está disponible", "The engine is unavailable");
    if (this.unavailable.has(game.Id))
      return this.t(
        "No se encuentra el ejecutable",
        "The executable cannot be found",
      );
    if (this.active)
      return this.t(
        "Ya hay una sesión en ejecución",
        "A session is already running",
      );
    return undefined;
  }
  showMenu(event: MouseEvent, game: Game) {
    event.preventDefault();
    const source = event.currentTarget as HTMLElement;
    const bounds = source.getBoundingClientRect();
    const pointer = event.type === "contextmenu" && event.clientX > 0;
    this.menu = {
      x: pointer ? event.clientX : bounds.left,
      y: pointer ? event.clientY : bounds.bottom + 6,
      items: [
        {
          label: this.t("Jugar", "Play"),
          icon: "play",
          disabled: !this.canLaunch(game),
          run: () => this.requestLaunch(game),
        },
        {
          label: this.t("Configurar", "Configure"),
          icon: "settings",
          run: () => this.openGame(game.Id, "profile"),
        },
        {
          label: game.IsFavorite
            ? this.t("Quitar de favoritos", "Remove from favorites")
            : this.t("Añadir a favoritos", "Add to favorites"),
          icon: "star",
          run: () => this.toggleFavorite(game),
        },
        {
          label: this.t("Abrir ubicación", "Open file location"),
          icon: "folder",
          disabled: this.unavailable.has(game.Id),
          run: () => this.openFolder("installation", game.Id),
        },
        {
          label: this.t("Partidas y copias", "Saves and copies"),
          icon: "save",
          run: () => (this.space = game.Id),
        },
        {
          label: this.t("Actualizar datos", "Refresh data"),
          icon: "refresh",
          disabled: this.unavailable.has(game.Id),
          run: () => this.refreshMetadata(game),
        },
        {
          label: this.t("Quitar de la biblioteca", "Remove from library"),
          icon: "trash",
          danger: true,
          disabled: this.active?.installationId === game.Id,
          run: () => this.requestRemoval(game),
        },
      ],
    };
  }
  launch(game: Game, trust = false) {
    const confirmed = this.launching === game;
    this.launching = null;
    void this.task(
      async () => {
        if (trust) this.games = await api.trust(game.Id, true);
        const session = await api.start(game.Id, confirmed, (update) =>
          this.#update(update),
        );
        this.#update(session);
        if (this.preferences.MinimizeOnLaunch && this.active) void host.minimize();
      },
      this.t("No se pudo iniciar la sesión", "The session could not start"),
    );
  }
  cancel() {
    const session = this.active;
    if (!session) return;
    void this.task(async () => {
      await api.cancel(session.id);
    });
  }

  add(directory: boolean) {
    void this.task(async () => {
      const path = await api.pick(directory);
      if (typeof path === "string") await this.#import([path]);
    });
  }
  drop(paths: string[]) {
    void this.task(() => this.#import(paths));
  }
  async #import(paths: string[]) {
    let added = 0;
    let skipped = 0;
    let first: Game | undefined;
    const detected = new Set<string>();
    try {
      for (const path of paths) {
        const result = await api.import(path);
        this.games = result.Games;
        added += result.Added;
        skipped += result.SkippedFolders;
        first ??= result.Imported[0];
        for (const game of result.Imported) detected.add(game.Id);
      }
    } finally {
      this.#artwork.clear();
      this.unavailable = new Set(
        [...this.unavailable].filter((id) => !detected.has(id)),
      );
    }
    if (!first) {
      this.toast({
        tone: "info",
        text: this.t(
          "No se encontraron ejecutables compatibles",
          "No supported executables were found",
        ),
        detail: this.t(
          "Se admiten ejecutables de Windows de 64 bits declarados por la instalación.",
          "64-bit Windows executables declared by the installation are supported.",
        ),
      });
      return;
    }
    this.folders = await api.folders({ type: "list" });
    if (this.route.page !== "settings") {
      if (detected.size === 1) this.openGame(first.Id);
      else this.open("library");
    }
    this.toast({
      tone: "success",
      text: this.#addedText(added),
      detail: skipped
        ? this.t(
            `${skipped} carpetas no se pudieron leer`,
            `${skipped} folders could not be read`,
          )
        : undefined,
    });
  }
  refreshMetadata(game: Game) {
    void this.task(
      async () => {
        const result = await api.import(game.ExecutablePath);
        this.games = result.Games;
        this.#artwork.clear();
        this.toast({
          tone: "success",
          text: this.t("Datos del título actualizados", "Title data refreshed"),
        });
      },
      this.t("No se pudo leer la instalación", "The installation is unreadable"),
    );
  }
  setTrusted(game: Game, enabled: boolean) {
    void this.task(async () => {
      this.games = await api.trust(game.Id, enabled);
    });
  }
  toggleFavorite(game: Game) {
    void this.task(async () => {
      this.games = await api.favorite(game.Id, !game.IsFavorite);
    });
  }
  requestRemoval(game: Game) {
    this.confirmation = {
      title: this.t(
        `¿Quitar ${game.Title} de la biblioteca?`,
        `Remove ${game.Title} from the library?`,
      ),
      body: this.t(
        "Los archivos del juego, las partidas y el perfil se conservan. Si vuelves a añadir el mismo ejecutable, recuperará su historial y su perfil.",
        "Game files, saves and the profile are kept. Adding the same executable again restores its history and profile.",
      ),
      confirm: this.t("Quitar", "Remove"),
      danger: true,
      run: () =>
        void this.task(async () => {
          this.games = await api.remove(game.Id);
          this.back = this.back.filter(
            (route) => route.page !== "game" || route.id !== game.Id,
          );
          if (this.route.page === "game" && this.route.id === game.Id)
            this.route = { page: "library" };
          this.toast({
            tone: "success",
            text: this.t(`${game.Title} quitado`, `${game.Title} removed`),
            action: {
              label: this.t("Deshacer", "Undo"),
              run: () => this.drop([game.ExecutablePath]),
            },
          });
        }),
    };
  }
  requestHistoryClear() {
    this.confirmation = {
      title: this.t("¿Borrar el historial?", "Clear the history?"),
      body: this.t(
        "Se eliminan los registros de sesión. El tiempo total de cada título se conserva.",
        "Session records are deleted. The total time of each title is kept.",
      ),
      confirm: this.t("Borrar historial", "Clear history"),
      danger: true,
      run: () =>
        void this.task(async () => {
          const result = await api.clearHistory();
          this.sessions = result.sessions;
          this.activity = result.activity;
          this.storageError = result.storageError;
        }),
    };
  }
  openFolder(folder: Folder, id?: string) {
    void this.task(
      () => api.openFolder(folder, id),
      folder === "saves" || folder === "logs" || folder === "backups"
        ? this.t(
            "La carpeta se crea con la primera sesión",
            "The folder is created by the first session",
          )
        : this.t("No se pudo abrir la carpeta", "The folder could not open"),
    );
  }

  artwork(id: string, landscape: boolean) {
    const key = `${id}:${landscape}`;
    let pending = this.#artwork.get(key);
    if (!pending) {
      pending = api.artwork(id, landscape).catch(() => {
        this.#artwork.delete(key);
        return null;
      });
      this.#artwork.set(key, pending);
    }
    return pending;
  }

  save(change: Partial<Preferences>) {
    this.preferences = { ...this.preferences, ...change };
    this.#unsaved = true;
    if (!this.#saving) void this.#persist();
  }
  async #persist() {
    this.#saving = true;
    try {
      while (this.#unsaved) {
        this.#unsaved = false;
        this.#stored = await api.preferences(this.preferences);
      }
      this.preferences = this.#stored;
    } catch (reason) {
      this.#unsaved = false;
      this.preferences = this.#stored;
      this.report(
        reason,
        this.t("No se pudo guardar el ajuste", "The setting was not saved"),
      );
    } finally {
      this.#saving = false;
    }
  }
  modified(keys: (keyof Preferences)[]) {
    return keys.some((key) => this.preferences[key] !== this.defaults[key]);
  }
  restore(keys: (keyof Preferences)[], text?: string) {
    const pick = (source: Preferences) =>
      Object.fromEntries(keys.map((key) => [key, source[key]]));
    const previous = pick(this.preferences);
    this.save(pick(this.defaults));
    if (text)
      this.toast({
        tone: "success",
        text,
        action: {
          label: this.t("Deshacer", "Undo"),
          run: () => this.save(previous),
        },
      });
  }
}

export const app = new Launcher();
