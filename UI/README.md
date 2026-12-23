# SXNG launcher

A WinUI 3 desktop launcher using Windows App SDK 2.7 and .NET 10.

```powershell
./dev.ps1 build -Area Launcher
./UI/SXNG.Launcher/bin/x64/Debug/net10.0-windows10.0.26100.0/SXNG.exe
```

## Structure

| Location | Responsibility |
| --- | --- |
| SXNG.Launcher/Themes | UI styles, colors and typography |
| SXNG.Launcher/MainWindow.* | Window layout, navigation and controller integration |
| SXNG.Launcher/Pages | Home, library, compatibility, sessions and controller mode |
| SXNG.Launcher/Services | Application presentation services |
| SXNG.Library | Local discovery, import and catalog persistence |

Use **Library → Add game** to select a folder or executable. Catalog metadata and favorites are stored in `%LOCALAPPDATA%/SXNG/game-library.json` or `SXNG_DATA_DIRECTORY`. The PE inspection action is read-only. See the [library contract](../docs/LIBRARY.md).

## Controls

| Action | Controller | Keyboard |
| --- | --- | --- |
| Navigate | D-pad or left stick | Arrow keys, Tab |
| Select | A | Enter |
| Game settings | Y | Y in controller mode |
| Back | B | Esc |
| Switch section | LB / RB | |
| Toggle controller mode | View | |
| Full screen | Menu | F11 |

The Play action, session history and engine-connected preferences are in development. See [roadmap](../docs/ROADMAP.md).
