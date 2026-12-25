# SXNG launcher

The new Windows x64 launcher is built with Tauri 2.13, Svelte 5, strict TypeScript, Vite, custom CSS and a Rust 2024 launcher core.

```powershell
./UI/SXNG.Tauri/dev.ps1 build
./UI/SXNG.Tauri/target/x86_64-pc-windows-msvc/debug/sxng-launcher.exe
```

| Location | Responsibility |
| --- | --- |
| SXNG.Tauri/src | Desktop interface, navigation, library and configuration |
| SXNG.Tauri/src-tauri | Native window, typed IPC and local dialogs |
| SXNG.Tauri/core | Library persistence, installation discovery, library folders, preferences, shared presets, play totals, storage and save copies, system information and runner supervision |
| SXNG.Launcher | Existing WinUI desktop launcher |
| SXNG.Library | Existing .NET discovery and catalog backend |

The launcher supports file and folder import by picker or drop, stable library identity, favorites, grid and list views, play totals, named control and engine presets assignable per title, a controller test view, watched library folders, storage usage with save copies, per-title overrides, read-only executable inspection, identified runner sessions, system information, searchable settings, language and appearance options, interface licenses, and full keyboard and controller navigation. Both clients use the local data directory described in the [library contract](../docs/LIBRARY.md). See the [Tauri launcher contract](../docs/LAUNCHER-TAURI.md) for toolchain, verification and integration status.

## Existing WinUI launcher

The shared build entry remains available for the Windows App SDK 2.7 and .NET 10 client during integration.

```powershell
./dev.ps1 build -Area Launcher
./UI/SXNG.Launcher/bin/x64/Debug/net10.0-windows10.0.26100.0/SXNG.exe
```

The [roadmap](../docs/ROADMAP.md) tracks native runtime overlay integration.
