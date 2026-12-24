# Tauri launcher

The Windows x64 launcher uses Tauri 2.13, Svelte 5, strict TypeScript, Vite and custom CSS. Its Rust 2024 core is built separately from the engine workspace. A local WebView2 window presents the catalog and session state. The runtime overlay and graphics backend belong to the engine.

## Build and verification

From the repository root with Node 24, pnpm 10.7.0, the Windows x64 C++ build tools and the WebView2 runtime installed:

```powershell
./UI/SXNG.Tauri/dev.ps1 build
./UI/SXNG.Tauri/target/x86_64-pc-windows-msvc/debug/sxng-launcher.exe
./UI/SXNG.Tauri/dev.ps1 verify -LabRoot ../SXNG-Lab
```

The build pins the Rust toolchain, restores the frontend from its lockfile, builds the engine runner from the same checkout and places it beside the launcher executable. Use `-Profile Release` for an optimized development executable. Packaging and distribution notice collection follow [the release checklist](RELEASES.md) and [the launcher inventory](../UI/SXNG.Tauri/THIRD-PARTY.md).

For a live frontend development session, build the runner first and set `SXNG_RUNNER_PATH` to its absolute path before running `pnpm tauri dev` in the launcher directory.

## Library and launcher settings

The Rust catalog consumes the existing PascalCase schema 1 `game-library.json` in `SXNG_DATA_DIRECTORY` or `%LOCALAPPDATA%/SXNG`. It retains installation GUIDs, first import dates, favorite flags and disconnected entries. The metadata contract is described in [the library documentation](LIBRARY.md). Folder scans import only declared AMD64 PE32+ executable candidates in a bounded traversal. Explicit file selection is also available. Discovery and inspection are read-only.

Writers use the existing exclusive `game-library.lock` and replace the JSON document with a flushed temporary file. An unknown schema or malformed document produces an error and stays intact. The UI requests artwork by catalog identity; the backend resolves declared PNG, JPEG or WebP images within the installation and bounds each returned payload. Images load when their cards enter the viewport.

The launcher reads and writes the existing `launcher-settings.json` fields for language, glass surfaces, animations, startup page and maximized startup. The UI includes a responsive side navigation, local library, favorites, read-only inspection, session history, project link and keyboard/controller focus mode. Controller input uses the WebView Gamepad API when available.

## Installation profiles

The library detail view opens a dedicated configuration page for the selected installation. Profiles are keyed by the catalog GUID in `launcher-title-profiles.json`; installations of the same title remain independent. Schema 1 stores optional `cacheMode` and `sessionTimeoutMs` overrides. An omitted or null value inherits the engine configuration. Writes use an exclusive profile lock and atomic document replacement. An unknown schema or invalid value is reported and preserved.

The runner is invoked with validated `--set` arguments built from saved overrides. Profiles are captured at session start; subsequent edits apply to later sessions. The launcher can ask the runner to resolve the effective settings through `session` without executing the guest. The result includes its values, origin and fallbacks. A resolved preview may create installation data; the engine's own `settings.json`, saves and cache remain under the engine's ownership. Terminal run reports retain effective configuration when the runner provides it.

| Profile group | Contract and planned controls |
| --- | --- |
| Session | Session deadline is available. Xbox Series S / X console profile, system language/region, launch behavior and compatibility overrides require consumer contracts. |
| Graphics | D3D12 adapter, a PS5 Pro-class quality and performance target, internal resolution, scaling, anti-aliasing, textures, anisotropic filtering, quality presets, ray tracing and pipeline policy. |
| Display | Monitor, window mode, aspect ratio, output resolution, FPS cap, VSync/tearing, frame pacing, HDR and color parameters. |
| Input | Devices, keyboard/mouse and controller bindings, dead zones, sensitivities, response curves, vibration and F10 shortcuts. |
| Audio | Output device, volume, channel configuration, buffer, latency and synchronization. |
| Performance | Memory and streaming budgets, asynchronous queues, compilation workers, prewarming and optional device features. |
| Data and cache | Conversion cache access is available. Cache budget, eviction and save tools require their corresponding services. |
| Diagnostics | Logging, crash diagnostics, timing, performance overlay and trace capture with controlled local retention. |

Pending controls are listed for integration planning. Future settings require typed validation, detected hardware capabilities, an effective value with origin/fallback and a defined application phase (live, renderer restart or next session). Portable named profiles should carry only supported tuning values; local paths and device identity should remain local. The runtime F10 overlay uses the same effective setting definitions when the corresponding engine consumers are connected.

Xbox Series S and X identify the guest console profiles. Plan three graphics presets: Series S, Series X and PS5 Pro. The PS5 Pro-class presentation target uses the Series X guest profile as its base and applies host-side quality and performance overrides. Its resolution, scaling, graphics features and frame pacing will resolve against the supported D3D12 renderer capabilities.

## Process and session boundary

The normal runner location is `sxng-runner.exe` next to the executable. Developers can override it with `SXNG_RUNNER_PATH`. Each command receives a catalog installation identifier rather than an arbitrary command line. The runner receives the selected absolute executable path, a separate data directory argument and its persisted installation GUID.

The read-only inspect operation accepts report schema 1. Inspection does not establish commercial compatibility. Launch requires explicit confirmation for trusted local synthetic executables. The runner owns execution and its guest resources. The launcher owns the runner process, captures bounded stdout/stderr, validates the report schema and waits for process exit. Cancellation terminates the runner and waits for its exit. During normal launcher shutdown an active worker is cancelled and joined.

Each start creates a unique session identifier and sends ordered running, cancelling and terminal events over a Tauri IPC channel. A snapshot permits initial loading and recovery. Exit code zero is completed; a nonzero guest exit, process failure or invalid report is failed; a cancelled launch is cancelled. The history contains the installation ID, session ID, title, start/end timestamps, terminal phase, guest exit code and diagnostic if available. A launcher-level lock serializes active sessions sharing a data directory. Terminal records are written atomically to `launcher-sessions.json`, with the most recent 100 records retained. The renderer does not receive a general-purpose shell or filesystem capability.

## Integration

The conversion has its own build and CI entry point while the shared product build remains on the existing launcher. Switch the shared default after the coordinated integration review. The [synthetic lab kit](https://github.com/highlatency504/SXNG/tree/lab/kits/launcher-tauri) covers discovery, legacy data, persistence, writer serialization, runner outcomes and event ordering. The native runner integration uses the same checked-out engine and synthetic guest fixture. Runtime overlay and its F10 controls are subsequent engine integration work.
