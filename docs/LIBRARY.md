# Local library

The launcher core in `UI/SXNG.Tauri/core` performs bounded discovery and catalog I/O. It does not depend on the window or the interface.

| Component | Responsibility |
| --- | --- |
| `discovery` | Find candidates, validate PE32+ AMD64 executables and read installation, application, executable and local artwork metadata from `MicrosoftGame.config`. |
| `catalog` | Import installations, preserve identifiers and update favorites. |
| `storage` | Persist versioned documents atomically and serialize writers with a lock file. |
| `folders` | Find new titles in the watched library folders. |

Folder discovery starts at the user-selected directory, descends up to three levels, skips linked directories and limits traversal to 2,000 directories. Executable declarations in a manifest identify folder candidates. An explicitly selected file may be imported if it passes PE32+ AMD64 validation. Discovery never starts the executable. Manifest metadata may also describe desktop GDK software, so discovery does not establish runtime compatibility.

The catalog uses the normalized absolute executable path as a case-insensitive key. Each installation retains its GUID, first import date and favorite flag on reimport. A different path denotes a different installation. The installation application identifier is metadata and may occur in multiple installations.

The library uses literal manifest metadata and local artwork contained within the manifest directory. Square artwork supplies icons and wider artwork supplies banners. Proportions are preserved and unavailable artwork falls back to the launcher design. Packaged language resource resolution is pending.

Schema 1 is stored as `game-library.json` in `SXNG_DATA_DIRECTORY` or `%LOCALAPPDATA%/SXNG`. Records with legacy artwork fields are resolved when the manifest is available. Offline installations remain in the catalog. An unreadable or unknown-version document is preserved and produces an error.

```powershell
./dev.ps1 verify -Area Launcher
```

The lab's [launcher kit](https://github.com/highlatency504/SXNG/tree/lab/kits/launcher-tauri) covers folder and file import, manifests, favorites, writer concurrency and failure handling.
