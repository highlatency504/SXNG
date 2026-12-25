(() => {
  const variant = new URLSearchParams(location.search);
  const minutes = (value) => new Date(Date.now() - value * 60000).toISOString();
  const id = (value) =>
    `00000000-0000-4000-8000-${String(value).padStart(12, "0")}`;
  const titles = [
    ["Aurora Drift", "2.4.1.0", "#ff5e3a", "#2b1055", true],
    ["Tidebreaker", "1.0.7.2", "#1fb6c9", "#07243b", true],
    ["Hollow Meridian", "1.12.0.0", "#d9a441", "#2a1a12", false],
    ["Glasswing", "0.9.3.0", "#7ed491", "#0d2f2a", true],
    ["Iron Orchard", "3.1.0.4", "#e2495b", "#1b0f1f", false],
    ["Night Courier", "1.5.2.0", "#8f7bff", "#12103a", false],
    ["Saltwind", "1.0.0.9", "#f3c9a0", "#294a5e", false],
    ["synthetic", null, null, null, false],
  ];
  const art = (index, wide) => {
    const [, , light, dark] = titles[index];
    if (!light) return null;
    const [w, h] = wide ? [1280, 720] : [480, 480];
    const peaks = Array.from({ length: 7 }, (_, step) => {
      const x = (w / 6) * step;
      const y = h * (0.52 + 0.2 * Math.sin(step * 1.9 + index * 1.3));
      return `${x},${y}`;
    }).join(" ");
    const ridge = Array.from({ length: 9 }, (_, step) => {
      const x = (w / 8) * step;
      const y = h * (0.7 + 0.12 * Math.sin(step * 2.3 + index));
      return `${x},${y}`;
    }).join(" ");
    const svg = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${w} ${h}"><defs><linearGradient id="s" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="${dark}"/><stop offset=".85" stop-color="${light}"/></linearGradient></defs><rect width="${w}" height="${h}" fill="url(#s)"/><circle cx="${w * 0.68}" cy="${h * 0.42}" r="${h * 0.15}" fill="#fff" fill-opacity=".82"/><polygon points="0,${h} ${peaks} ${w},${h}" fill="${dark}" fill-opacity=".62"/><polygon points="0,${h} ${ridge} ${w},${h}" fill="${dark}"/></svg>`;
    return `data:image/svg+xml;base64,${btoa(svg)}`;
  };
  const games = variant.has("empty")
    ? []
    : titles.map(([title, version, , , favorite], index) => ({
        Id: id(index + 1),
        Title: title,
        ExecutablePath: `D:\\Library\\${title.replaceAll(" ", "")}\\bin\\${title.replaceAll(" ", "")}.exe`,
        TitleId: version ? `53584E${(index + 16).toString(16).toUpperCase()}` : null,
        Version: version,
        ArtworkPath: null,
        ImportedAt: minutes(1440 * (index + 3)),
        IsFavorite: favorite,
        IsTrusted: variant.has("trusted") && index < 3,
        Artwork: null,
      }));
  const config = {
    cacheMode: { value: "readWrite", origin: "default", fallback: null },
    sessionTimeoutMs: { value: 60000, origin: "commandLine", fallback: null },
    ignored: [],
  };
  const record = (index, game, started, seconds, phase, exit, detail = null) => ({
    id: id(100 + index),
    installationId: games[game]?.Id ?? id(99),
    title: titles[game][0],
    phase,
    startedAt: minutes(started),
    endedAt: new Date(Date.parse(minutes(started)) + seconds * 1000).toISOString(),
    guestExitCode: exit,
    detail,
    effectiveProfile: exit === null ? null : config,
  });
  let history = games.length
    ? [
        record(1, 0, 95, 3480, "completed", 0),
        record(2, 1, 60 * 21, 5400, "completed", 0),
        record(3, 4, 60 * 25, 12, "failed", null, 'Runner exited with exit code: 11. {"schemaVersion":1,"phase":"wait","message":"guest process exceeded its execution deadline"}'),
        record(4, 0, 60 * 47, 7260, "completed", 0),
        record(5, 2, 60 * 73, 2400, "cancelled", null),
        record(6, 3, 60 * 98, 4100, "completed", 0),
        record(7, 0, 60 * 145, 1900, "completed", 0),
      ]
    : [];
  const activity = () => {
    const totals = {};
    for (const entry of history) {
      const seconds = Math.round(
        (Date.parse(entry.endedAt) - Date.parse(entry.startedAt)) / 1000,
      );
      const current = (totals[entry.installationId] ??= {
        sessions: 0,
        totalSeconds: 0,
        lastStartedAt: entry.startedAt,
      });
      current.sessions += 1;
      current.totalSeconds += seconds;
    }
    return totals;
  };
  const defaults = {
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
  let preferences = {
    ...defaults,
    Language: variant.get("lang") ?? "es",
    UseGlass: !variant.has("graphite"),
    Accent: variant.get("accent") ?? "aqua",
    InterfaceScale: Number(variant.get("scale") ?? 100),
  };
  let writes = 0;
  const MIB = 1048576;
  const copy = (value, age, bytes, automatic) => ({
    id: id(700 + value),
    createdAt: minutes(age),
    automatic,
    files: 6,
    bytes: bytes * MIB,
  });
  let usage = games.length
    ? [
        [1, 182, 1240, 36, [copy(1, 100, 182, true), copy(2, 60 * 48, 176, false), copy(3, 60 * 24 * 40, 90, false)]],
        [2, 64, 2310, 12, [copy(4, 60 * 22, 64, true)]],
        [3, 9, 420, 3, []],
        [4, 28, 0, 5, []],
        [42, 14, 96, 0, []],
      ].map(([index, saves, cache, logs, backups]) => ({
        id: id(index),
        title: titles[index - 1]?.[0] ?? null,
        saves: saves * MIB,
        cache: cache * MIB,
        logs: logs * MIB,
        backups,
      }))
    : [];
  const storage = () => ({
    installations: usage,
    freeBytes: 412316860416,
    totalBytes: 1999307276288,
  });
  let removed = games.length
    ? [
        { id: id(60), title: "Ember Coast", executablePath: "D:\\Library\\EmberCoast\\bin\\EmberCoast.exe", available: true },
        { id: id(61), title: "Quiet Static", executablePath: "F:\\Old drive\\QuietStatic\\QuietStatic.exe", available: false },
      ]
    : [];
  let live = null;
  let catalog = games;
  const profiles = {};
  const callbacks = new Map();
  let sequence = 1;
  const sessions = () => ({
    sessions: live ? [live, ...history] : history,
    storageError: null,
    activity: activity(),
  });
  const library = () => ({
    games: catalog,
    unavailable: catalog.length ? [id(7)] : [],
  });
  const buttons = "a b x y leftBumper rightBumper leftTrigger rightTrigger view menu leftStick rightStick up down left right".split(" ");
  const stick = { deadZone: 10, outerZone: 98, curve: "linear", invertX: false, invertY: false };
  const base = "00000000-0000-0000-0000-000000000001";
  const initial = {
    controls: {
      buttons: Object.fromEntries(buttons.map((button) => [button, button])),
      swapSticks: false,
      leftStick: stick,
      rightStick: stick,
      leftTrigger: { start: 5, end: 100 },
      rightTrigger: { start: 5, end: 100 },
      vibration: { grips: 100, triggers: 100 },
      keys: Object.fromEntries(
        "Space KeyC KeyR KeyF KeyQ KeyE Mouse2 Mouse0 Tab Escape ShiftLeft Mouse1 ArrowUp ArrowDown ArrowLeft ArrowRight KeyW KeyS KeyA KeyD"
          .split(" ")
          .map((code, index) => [
            [...buttons, "moveUp", "moveDown", "moveLeft", "moveRight"][index],
            code,
          ]),
      ),
      mouse: { sensitivity: 100, invertY: false },
    },
    engine: { cacheMode: null, sessionTimeoutMs: null },
  };
  const stores = Object.fromEntries(
    Object.entries(initial).map(([kind, settings]) => [
      kind,
      {
        initial: settings,
        defaultPreset: base,
        presets: [{ id: base, name: "Default", settings }],
        assignments: {},
      },
    ]),
  );
  stores.controls.presets.push({
    id: id(901),
    name: "Racing",
    settings: { ...initial.controls, leftStick: { ...stick, deadZone: 4, curve: "precise" } },
  });
  const preset = ({ kind, action }) => {
    const store = stores[kind];
    const find = (target) => store.presets.find((entry) => entry.id === target);
    if (action.type === "create")
      store.presets.push({
        id: id(910 + sequence++),
        name: action.name,
        settings: action.settings ?? initial[kind],
      });
    if (action.type === "update") find(action.id).settings = action.settings;
    if (action.type === "rename") find(action.id).name = action.name;
    if (action.type === "setDefault") store.defaultPreset = action.id;
    if (action.type === "remove") {
      store.presets = store.presets.filter((entry) => entry.id !== action.id);
      if (store.defaultPreset === action.id) store.defaultPreset = base;
      for (const [game, value] of Object.entries(store.assignments))
        if (value === action.id) delete store.assignments[game];
    }
    if (action.type === "assign") {
      if (action.id) store.assignments[action.installation] = action.id;
      else delete store.assignments[action.installation];
    }
    return store;
  };
  let folders = {
    scanOnStart: false,
    folders: games.length ? ["D:\\Library", "E:\\More titles"] : [],
  };
  if (variant.has("pad")) {
    const vendors = { playstation: "054c", nintendo: "057e", xbox: "045e" };
    const pad = {
      index: 0,
      id: `Synthetic Controller (STANDARD GAMEPAD Vendor: ${vendors[variant.get("pad")] ?? "045e"} Product: 0001)`,
      connected: true,
      mapping: "standard",
      timestamp: 1,
      axes: [0, 0, 0, 0],
      buttons: Array.from({ length: 17 }, () => ({ pressed: false, touched: false, value: 0 })),
      vibrationActuator: {
        effects: ["dual-rumble", "trigger-rumble"],
        playEffect: async (kind, options) => {
          window.previewPad.effects.push([kind, options]);
          return "complete";
        },
      },
    };
    navigator.getGamepads = () => [pad];
    window.previewPad = {
      effects: [],
      axes: (...values) => {
        pad.axes = values;
        pad.timestamp += 1;
      },
      press: (index, value = 1) => {
        pad.buttons[index] = { pressed: value > 0.1, touched: value > 0, value };
        pad.timestamp += 1;
      },
    };
  }
  const handlers = {
    presets: preset,
    export_preset: () => true,
    import_preset: ({ kind }) =>
      preset({ kind, action: { type: "create", name: "Imported", settings: null } }),
    library_folders: ({ action }) => {
      if (action.type === "remove")
        folders = {
          ...folders,
          folders: folders.folders.filter((path) => path !== action.path),
        };
      if (action.type === "scanOnStart")
        folders = { ...folders, scanOnStart: action.enabled };
      return folders;
    },
    scan_folders: () => ({
      library: { Games: catalog, Imported: [], Added: 0, SkippedFolders: 0 },
      missing: ["E:\\More titles"],
    }),
    bootstrap: () => ({
      ...library(),
      preferences,
      defaultPreferences: defaults,
      preferencesError: variant.has("damaged")
        ? "expected value at line 1 column 1"
        : null,
      runnerAvailable: !variant.has("norunner"),
      version: "0.1.0",
      dataDirectory: "D:\\SXNG\\Data",
    }),
    library,
    sessions,
    favorite: ({ id: target, enabled }) =>
      (catalog = catalog.map((game) =>
        game.Id === target ? { ...game, IsFavorite: enabled } : game,
      )),
    trust: ({ id: target, enabled }) =>
      (catalog = catalog.map((game) =>
        game.Id === target ? { ...game, IsTrusted: enabled } : game,
      )),
    remove_game: ({ id: target }) => {
      const { Title, ExecutablePath } = catalog.find((game) => game.Id === target);
      removed = [...removed, { id: target, title: Title, executablePath: ExecutablePath, available: true }];
      return (catalog = catalog.filter((game) => game.Id !== target));
    },
    removed_games: () => removed,
    import_games: ({ path }) => {
      const entry = removed.find((title) => title.executablePath === path);
      if (entry) {
        removed = removed.filter((title) => title !== entry);
        catalog = [
          ...catalog,
          games.find((game) => game.Id === entry.id) ?? {
            ...games[7],
            Id: entry.id,
            Title: entry.title,
            ExecutablePath: path,
          },
        ];
      }
      return {
        Games: catalog,
        Imported: catalog.filter((game) => game.ExecutablePath === path),
        Added: entry ? 1 : 0,
        SkippedFolders: 0,
      };
    },
    storage_usage: storage,
    clear_storage: ({ area, id: target }) => {
      usage = usage.map((entry) =>
        !target || entry.id === target ? { ...entry, [area]: 0 } : entry,
      );
      return storage();
    },
    backups: ({ id: target, action }) => {
      usage = usage.map((entry) => {
        if (entry.id !== target) return entry;
        const current = (automatic) => ({
          ...copy(20 + sequence++, 0, 0, automatic),
          bytes: entry.saves,
        });
        if (action.type === "create")
          return { ...entry, backups: [current(false), ...entry.backups] };
        if (action.type === "remove")
          return {
            ...entry,
            backups: entry.backups.filter((item) => item.id !== action.backup),
          };
        return {
          ...entry,
          saves: entry.backups.find((item) => item.id === action.backup).bytes,
          backups: [current(true), ...entry.backups],
        };
      });
      return storage();
    },
    artwork: ({ id: target, landscape }) => {
      const index = Number(target.slice(-12)) - 1;
      return titles[index] ? art(index, landscape) : null;
    },
    inspect_game: () => ({
      schemaVersion: 1,
      architecture: "x64",
      entryPointRva: 5312,
      sections: [".text", ".rdata", ".data", ".pdata", ".reloc"],
      imports: ["kernel32.dll", "d3d12_xs.dll", "xgameruntime.dll", "xaudio2_9.dll"],
      hasTls: true,
    }),
    title_profile: ({ id: target }) =>
      profiles[target] ?? { cacheMode: null, sessionTimeoutMs: null },
    save_title_profile: ({ id: target, profile }) => (profiles[target] = profile),
    resolve_title_profile: () => config,
    set_preferences: async ({ preferences: next }) => {
      if (variant.has("slow"))
        await new Promise((resolve) => setTimeout(resolve, writes++ ? 5 : 120));
      window.previewWrites = [...(window.previewWrites ?? []), next];
      return (preferences = next);
    },
    clear_history: () => {
      history = [];
      return sessions();
    },
    system_info: () => ({
      windows: "Windows 11 25H2 (26200.7462)",
      processor: "Synthetic CPU 16-Core Processor",
      logicalProcessors: 32,
      memoryBytes: 34276372480,
      memoryAvailableBytes: 19327352832,
      storageFreeBytes: 412316860416,
      storageTotalBytes: 1999307276288,
      adapters: [
        {
          name: "Synthetic Graphics 16 GB",
          dedicatedMemoryBytes: 17095983104,
          driverVersion: "32.0.15.9186",
          featureLevel: "12_2",
          software: false,
        },
      ],
      runner: {
        available: !variant.has("norunner"),
        path: "C:\\Program Files\\SXNG\\sxng-runner.exe",
        modifiedAt: minutes(600),
      },
      dataDirectory: "D:\\SXNG\\Data",
    }),
    start_session: ({ id: target, updates }) => {
      const game = catalog.find((entry) => entry.Id === target);
      live = {
        id: id(500 + sequence),
        installationId: target,
        title: game.Title,
        phase: "running",
        startedAt: new Date().toISOString(),
        endedAt: null,
        guestExitCode: null,
        detail: null,
        effectiveProfile: null,
      };
      const channel = Number(String(updates).replace(/\D/g, ""));
      let index = 0;
      handlers.emit = (message) =>
        callbacks.get(channel)?.({ index: index++, message });
      handlers.emit(live);
      return live;
    },
    cancel_session: () => {
      const target = live;
      handlers.emit({ ...target, phase: "cancelling" });
      setTimeout(() => {
        live = null;
        const ended = {
          ...target,
          phase: "cancelled",
          endedAt: new Date().toISOString(),
        };
        history = [ended, ...history];
        handlers.emit(ended);
      }, 700);
    },
  };
  window.__TAURI_INTERNALS__ = {
    metadata: {
      currentWindow: { label: "main" },
      currentWebview: { label: "main", windowLabel: "main" },
    },
    transformCallback: (callback) => {
      const key = sequence++;
      callbacks.set(key, callback);
      return key;
    },
    unregisterCallback: (key) => callbacks.delete(key),
    invoke: async (command, args = {}) => {
      if (command === "plugin:window|is_maximized") return false;
      if (command === "plugin:window|is_fullscreen") return false;
      if (command.startsWith("plugin:")) return null;
      const handler = handlers[command];
      if (!handler) throw new Error(`Preview host has no handler for ${command}.`);
      return structuredClone(
        (await handler(JSON.parse(JSON.stringify(args)))) ?? null,
      );
    },
  };
  window.__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener: () => {} };
})();
