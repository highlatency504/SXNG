# Tauri launcher

The Windows x64 launcher uses Tauri 2.13, Svelte 5, strict TypeScript, Vite and custom CSS. Its Rust 2024 core is built separately from the engine workspace. A local WebView2 window presents the catalog and session state. The runtime overlay and graphics backend belong to the engine.

## Build and verification

From the repository root with Node 24, pnpm 10.7.0, the Windows x64 C++ build tools and the WebView2 runtime installed:

```powershell
./UI/SXNG.Tauri/dev.ps1 build
./UI/SXNG.Tauri/target/x86_64-pc-windows-msvc/debug/sxng-launcher.exe
./UI/SXNG.Tauri/dev.ps1 verify -LabRoot ../SXNG-Lab
```

The build pins the Rust toolchain, restores the frontend from its lockfile, builds the engine workspace from the same checkout and places the runner and its guest modules beside the launcher executable. Use `-Profile Release` for an optimized development executable. Packaging and distribution notice collection follow [the release checklist](RELEASES.md) and [the launcher inventory](../UI/SXNG.Tauri/THIRD-PARTY.md).

For a live frontend development session, build the runner first and set `SXNG_RUNNER_PATH` to its absolute path before running `pnpm tauri dev` in the launcher directory.

The [synthetic lab kit](https://github.com/highlatency504/SXNG/tree/lab/kits/launcher-tauri) also serves the interface in a browser with a simulated host, which is the quickest way to review layout, themes, languages and session states without a runner or a real library.

## Interface

Opening the launcher again brings the open window to the front. A process started with `SXNG_DATA_DIRECTORY` always opens its own window, because it uses a separate library.

The window has no system frame. The launcher draws its own title area, which drags the window, toggles maximize on double click and holds the minimize, maximize and close controls. Closing during an active session asks for confirmation before the session is cancelled.

| Page | Content |
| --- | --- |
| Home | Featured title beside its landscape artwork, played titles, titles not played yet, the last seven days and the latest sessions |
| Library | Grid or list, filters for favorites, not played and unavailable titles, name search and four sort orders |
| Title | Launch, play totals and three tabs: summary, assigned profiles with title overrides, and executable inspection |
| Activity | Weekly chart, retained totals and a session history filtered by result |
| System | Engine runner state, graphics adapters, processor, memory, storage and a copyable report |
| Settings | Eight sections with their own navigation and search: general, appearance, library, storage, controls, engine, shortcuts and about |

Sizes derive from the root font size, which grows with the window so the layout keeps its proportions on large displays. Layout changes depend on the page width measured in that size, so they also follow the interface size setting. Chromium only evaluates a container query again when its container changes size, so the shell watches an element of one `rem` and measures itself again when that unit changes. The smallest window is 760 by 560. Controller mode opens full screen, raises that size further, shows button hints, hides the desktop window controls and keeps the focus on a usable control after every page change. The top bar holds the wordmark, the five sections, search, controller mode and the window controls. On narrow windows only the current section keeps its label, and the smallest ones show icons only. It reports the engine only when the runner is unavailable. Titles without declared artwork use a generated placeholder with stable colors. Animations follow the launcher setting and the Windows reduced motion preference.

| Input | Action |
| --- | --- |
| `Ctrl+K` | Search titles, pages, commands and settings |
| `Ctrl+F` | Focus the search of the library or the settings |
| `Ctrl+,` | Open the settings |
| `Ctrl+1` to `Ctrl+5` | Open a page |
| `Alt+Left`, mouse back button | Return to the previous page |
| `F11` | Toggle full screen |
| Arrow keys, D-pad or left stick | Move the focus spatially in controller mode |
| A, B, Y, Menu | Select, back, favorite and play |
| LB, RB | Previous or next page |
| LT, RT | Previous or next settings section or title tab |

A failed session shows a sentence in the interface language that depends on the phase in the runner report, with the exit code and the raw text below it. Reaching the session deadline is reported as a time limit and links to the title configuration.

Controller input uses the WebView Gamepad API and is ignored while the launcher window is not focused, so a running title does not move the launcher.

The interface size can be set between 80% and 130%. Button icons follow the connected controller through its USB vendor identifier, or stay on Xbox, PlayStation or Nintendo names when one is chosen. With `MinimizeOnLaunch` the window is minimized while a session runs and restored when it ends.

### Settings catalog

`src/settings.ts` lists every setting with its section, its names in both languages, additional search words and the preference it edits. The settings rows, both searches and the reset actions read that list. A search ignores case and accents, and choosing a result opens its section, focuses the control and highlights it. A row whose value differs from its default shows a reset action. A section and the whole set can also be reset, with an undo in the notice. The defaults come from the backend, and resets leave out the language, presets, folders and title data.

Changes apply to the interface at once. The launcher sends one write at a time and always finishes with the latest values, so dragging a slider cannot leave an older value stored. A failed write restores the last stored values and reports the reason.

## Visual identity

| Element | Definition |
| --- | --- |
| Display type | Saira variable, used for the wordmark, headings and the session clock |
| Text type | Archivo variable, used for every other text |
| Wordmark | The text `SXNG` in Saira, weight 900 and width 125%, with `skewX(-20deg) scaleX(1.16)`, a light gradient and the X in the default accent color |
| Icons | Phosphor regular, duotone for the current section and fill for active or transport controls |
| Accent | `#22e3dd` by default, reserved for the primary action, the current section and live state |
| Slant | The 20 degree angle of the wordmark repeats in the artwork edge, the primary action and the current section |

The Glass theme lights the window with a blurred copy of the title artwork. Panels, the scrolled top bar, menus, dialogs and the session dock are translucent and blur what lies behind them. Graphite uses opaque surfaces without blur. The intensity of the artwork light can be set between 20% and 140%.

The accent can be one of six colors or follow the artwork. In that mode the launcher reduces the square artwork of the current title to 32 by 32 pixels, finds its strongest hue in OKLab and uses it with a fixed lightness and chroma, so every result keeps the same contrast. Artwork without a clear hue uses the default accent. The remaining accent tones are derived in CSS from that single color. The wordmark keeps its own colors, and the storage chart uses fixed colors that do not depend on the accent.

A web page can reuse the two families, the wordmark definition and the default accent without image assets.

`backdrop-filter` only samples content up to the nearest ancestor with opacity, a mask, a filter, a clip path or the matching `will-change`. The page container therefore animates position only, and scroll fading is applied to the backdrop rather than to the content.

## Library and launcher settings

The Rust catalog consumes the existing PascalCase schema 1 `game-library.json` in `SXNG_DATA_DIRECTORY` or `%LOCALAPPDATA%/SXNG`. It retains installation GUIDs, first import dates, favorite flags and disconnected entries. The metadata contract is described in [the library documentation](LIBRARY.md). Folder scans import only declared AMD64 PE32+ executable candidates in a bounded traversal. Explicit file selection is also available. Discovery and inspection are read-only.

Writers use the existing exclusive `game-library.lock` and replace the JSON document with a flushed temporary file. An unknown schema or malformed document produces an error and stays intact. The UI requests artwork by catalog identity; the backend resolves declared PNG, JPEG or WebP images within the installation and bounds each returned payload. Images load when their cards enter the viewport.

Removing a title deletes only its catalog entry. Game files, saves, cache and profile stay in place. The removed GUID, title, executable path and first import date are kept in `launcher-removed.json` (schema 1); importing the same executable again restores that identity and therefore its profile, saves and play totals. The library settings list the removed titles and can bring back the ones whose executable is available. Entries written before the title was recorded show the executable name. The favorite flag is not restored. A title with a running session cannot be removed.

The launcher reads and writes the existing `launcher-settings.json` fields for language, glass surfaces, animations, startup page and maximized startup. It adds `LibraryView` (`grid` or `list`), `LibrarySort` (`recent`, `title`, `added` or `playtime`), `ControllerOnConnect`, `ButtonPrompts` (`auto`, `xbox`, `playstation` or `nintendo`), `InterfaceScale` (80 to 130), `AmbientArtwork`, `AmbientIntensity` (20 to 140), `Accent` (`aqua`, `blue`, `violet`, `pink`, `orange`, `lime` or `artwork`), `CoverSize` (`small`, `medium` or `large`), `MinimizeOnLaunch` and `BackupBeforeSession`. Unknown values fall back to their defaults. A document that cannot be read moves to `launcher-settings.rejected.json`, the launcher opens with its defaults and says so. The WinUI launcher rewrites the document without the added fields, which then return to their defaults.

Importing a folder that contains titles remembers it in `launcher-folders.json` (schema 1, up to 32 folders). The library settings list those folders, forget them without touching their titles, and scan them on request or when the launcher starts. A scan adds new installations and refreshes known ones, but leaves out the ones removed from the catalog; only an explicit import restores those. Folders on a disconnected drive are reported and kept.

## Storage and save copies

The storage settings show the space used by the saves, save copies, conversion cache and logs of each installation, including installations whose title is no longer in the library. The measurement reads directory entries only and does not follow links.

Clearing the cache or the logs removes the content of that directory and keeps the directory. It is available for one title or for all of them, and the installation of the active session is left out when clearing all. The engine creates the converted resources again when they are needed.

A save copy is stored outside the installation space, so it also survives a manual removal of that space:

```text
backups/<installation GUID>/<copy GUID>/
  backup.json   schema 1: installation, creation time, origin, file count and size
  saves/        copy of the guest file root
```

| Operation | Behavior |
| --- | --- |
| Create | Copies `saves/` to a partial directory and renames it once its record is complete. Requires at least one file. |
| Restore | Creates an automatic copy of the current saves unless an identical one exists, copies the selected one beside `saves/` and exchanges both directories by renaming. A failed exchange puts the current saves back. |
| Delete | Removes the selected copy after confirmation. |
| Copy before playing | With `BackupBeforeSession`, creates an automatic copy at the start of a session when no copy matches the current names, sizes and modification times. The latest 5 automatic copies are kept, and the ones created by the user are never removed. |

Clearing, copying and restoring take the `session.lock` described in the [session contract](SESSIONS.md), so they are refused while any runner uses the installation and a session cannot start in the middle of them. Links are never followed: a link in place of `cache/` or `logs/` is refused, a link inside them is removed without touching its target, and saves that contain a link are not copied. When the copy before playing fails, the session ends with an explanation and the title does not start. Copies with a damaged record are not listed and stay on disk.

## Shared presets

Settings that several titles can share are stored as named presets. Controls use `launcher-control-presets.json` and engine settings use `launcher-engine-presets.json`. Both documents have the same schema 1 structure: the preset list, the default preset and the assignments from installation GUID to preset. The base preset has a fixed identifier; it can be edited and reset, but not renamed or removed. Removing another preset returns its titles to the default one. Names have 1 to 40 characters and are unique without regard to case.

The value used for a title is resolved in this order:

1. The override saved for that title, for engine settings only.
2. The preset assigned to the title.
3. The default preset.
4. The engine configuration, for values that remain unset. The session limit is the exception described in [installation profiles](#installation-profiles).

A preset can be exported to a JSON file and imported as a new preset. The file holds a format name, a version, the preset name and its settings, without paths, titles or identifiers. An import is limited to 64 KB and is rejected as a whole when its format, version, fields or ranges are not valid. The native backend opens both file dialogs, so the interface never supplies a path.

### Control presets

| Group | Settings |
| --- | --- |
| Buttons | Physical source for each of the 16 console buttons, or none |
| Sticks | Dead zone, full travel, response curve and axis inversion per stick, and stick swap |
| Triggers | Start and end of travel per trigger |
| Vibration | Strength for the grips and for the triggers |
| Keyboard and mouse | One input for each console button and left stick direction, mouse sensitivity and vertical inversion |

Keys are stored as physical positions (`KeyboardEvent.code`) and shown with the names of the active keyboard layout. Mouse buttons use `Mouse0` to `Mouse4` and the wheel uses `WheelUp` and `WheelDown`. Assigning an input that is already in use swaps both assignments.

The controls section draws the state of the connected controller after applying the preset. Its test mode stops the controller from moving the interface until the right face button is held or Esc is pressed. Vibration can be tested when the WebView reports the corresponding effect.

Each session captures the control preset of its title at start. While it holds the session lock, the launcher writes the resolved preset to `launcher-input-profile.json` and passes that file to the runner with `--input-profile`. The engine applies it to controllers, keyboard and mouse as described in the [input contract](INPUT.md#input-profile). Later edits apply to the next session. A preset document that cannot be read stops the launch and is preserved. The launcher and the runner must come from the same build, because earlier runners reject the argument.

## Installation profiles

The library detail view opens a dedicated configuration page for the selected installation, with its assigned presets and its own overrides. Overrides are keyed by the catalog GUID in `launcher-title-profiles.json`; installations of the same title remain independent. Schema 1 stores optional `cacheMode` and `sessionTimeoutMs` overrides. An omitted or null value inherits the assigned preset. A session started from the launcher has no time limit unless a preset or a title sets one from 1 to 600 seconds, so the launcher always passes the limit and sends 0 for none. That value takes precedence over the engine's own `settings.json`. Writes use an exclusive profile lock and atomic document replacement. An unknown schema or invalid value is reported and preserved.

The runner is invoked with validated `--set` arguments built from the title overrides and the engine preset. Profiles are captured at session start; subsequent edits apply to later sessions. The launcher can ask the runner to resolve the effective settings through `session` without executing the guest. The result includes its values, origin and fallbacks. A resolved preview may create installation data; the engine's own `settings.json`, saves and cache remain under the engine's ownership. Terminal run reports retain effective configuration when the runner provides it.

| Profile group | Contract and planned controls |
| --- | --- |
| Session | Session deadline is available. Xbox Series S / X console profile, system language/region, launch behavior and compatibility overrides require consumer contracts. |
| Graphics | D3D12 adapter, a PS5 Pro-class quality and performance target, internal resolution, scaling, anti-aliasing, textures, anisotropic filtering, quality presets, ray tracing and pipeline policy. |
| Display | Monitor, window mode, aspect ratio, output resolution, FPS cap, VSync/tearing, frame pacing, HDR and color parameters. |
| Input | Control presets apply to controllers, keyboard and mouse in each session. Device selection and F10 shortcuts are pending. |
| Audio | Output device, volume, channel configuration, buffer, latency and synchronization. |
| Performance | Memory and streaming budgets, asynchronous queues, compilation workers, prewarming and optional device features. |
| Data and cache | Conversion cache access, storage usage, cache removal and save copies are available. A cache budget and eviction require their corresponding services. |
| Diagnostics | Logging, crash diagnostics, timing, performance overlay and trace capture with controlled local retention. |

Pending controls are listed for integration planning. Future settings require typed validation, detected hardware capabilities, an effective value with origin/fallback and a defined application phase (live, renderer restart or next session). The runtime F10 overlay uses the same effective setting definitions when the corresponding engine consumers are connected.

Xbox Series S and X identify the guest console profiles. Plan three graphics presets: Series S, Series X and PS5 Pro. The PS5 Pro-class presentation target uses the Series X guest profile as its base and applies host-side quality and performance overrides. Its resolution, scaling, graphics features and frame pacing will resolve against the supported D3D12 renderer capabilities.

## Process and session boundary

The normal runner location is `sxng-runner.exe` next to the executable. Developers can override it with `SXNG_RUNNER_PATH`. Each command receives a catalog installation identifier rather than an arbitrary command line. The runner receives the selected absolute executable path, a separate data directory argument and its persisted installation GUID.

The read-only inspect operation accepts report schema 1. Inspection does not establish commercial compatibility. Launch requires explicit confirmation for trusted local synthetic executables. The confirmation can be remembered per title as `IsTrusted` in the catalog, is changed from the title configuration and ends when the title is removed. The backend refuses a start that is neither confirmed nor trusted. The runner owns execution and its guest resources. The launcher owns the runner process, captures bounded stdout/stderr, validates the report schema and waits for process exit. Cancellation terminates the runner and waits for its exit. During normal launcher shutdown an active worker is cancelled and joined. The runner belongs to a Windows job owned by the launcher, so an abnormal launcher exit also ends the runner and its guest and releases the installation.

Each start creates a unique session identifier and sends ordered running, cancelling and terminal events over a Tauri IPC channel. A snapshot permits initial loading and recovery. Exit code zero is completed; a nonzero guest exit, process failure or invalid report is failed; a cancelled launch is cancelled. The history contains the installation ID, session ID, title, start/end timestamps, terminal phase, guest exit code and diagnostic if available. A launcher-level lock serializes active sessions sharing a data directory. Terminal records are written atomically to `launcher-sessions.json`, with the most recent 100 records retained. The renderer does not receive a general-purpose shell or filesystem capability. Its window permissions are limited to closing, minimizing, restoring, focusing, maximizing, full screen, dragging and drop events. The `open_folder` command accepts a folder kind and a catalog identifier, never a path from the renderer.

Play totals live in `launcher-activity.json` (schema 1): session count, total seconds and last start per installation GUID. The document is seeded from the retained history the first time and updated when a session ends, so totals continue beyond the 100 session records. Clearing the history empties `launcher-sessions.json`, preserves the totals and is refused while a session runs. An unknown activity schema is reported and preserved.

## System information

The System page reads the Windows release, processor name, logical processors, memory, free space on the data volume, DXGI adapters and the runner file. The data stays on the page; the copy action writes a text report to the clipboard at the user's request.

These Win32 calls hold the following invariants:

- Registry reads pass a live buffer and its exact size in bytes, restrict the value type and use the text only up to its first terminator.
- `GlobalMemoryStatusEx` receives a structure whose `dwLength` is set to its own size, and `GetDiskFreeSpaceExW` receives a terminated path and pointers to live local integers.
- DXGI interfaces are owned by their `windows` wrappers and released when the query returns. Enumeration is bounded to 16 adapters.
- Feature levels are probed with `D3D12CreateDevice` and a null output pointer, which validates support without creating a device.

## Integration

The shared `dev.ps1` builds and verifies the launcher through `UI/SXNG.Tauri/dev.ps1`. This client replaces the earlier WinUI launcher and .NET catalog, and keeps reading the library and settings documents they created. The [synthetic lab kit](https://github.com/highlatency504/SXNG/tree/lab/kits/launcher-tauri) covers discovery, legacy data, persistence, shared presets, library folders, storage, save copies, writer serialization, runner outcomes and event ordering. The native runner integration uses the same checked-out engine and synthetic guest fixture. The preview harness in the same kit uses synthetic titles only. Runtime overlay and its F10 controls are subsequent engine integration work.
