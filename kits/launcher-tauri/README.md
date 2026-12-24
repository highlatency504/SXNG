# Tauri launcher checks

Run the Windows x64 checks against the matching product checkout with Rust 1.98.1 on PATH.

```powershell
./kits/launcher-tauri/check.ps1 -ProductRoot <product-checkout>
```

The check uses temporary catalogs and copies of its own synthetic executable. It validates manifest discovery, stable catalog identities and favorites, removal and identity recovery, legacy schema and settings, library view preferences, isolated title profiles, control and engine presets with their assignment, resolution order and file exchange, the control preset passed to each session, watched library folders, play totals that outlive a cleared history, the host system report, malformed data preservation, concurrent writers, runner inspection response validation, success, failure, cancellation, shutdown and history recovery. The synthetic runner exercises the launcher process contract without loading any external software.

Pass the actual runner from the matching product build to exercise the inspection response, installation preparation, synthetic native guest protocol, identified terminal event, saved output, the input profile accepted by the engine, cancellation, and guest process teardown after cancellation and after the launcher process ends as well.

```powershell
./kits/launcher-tauri/check.ps1 -ProductRoot <product-checkout> -EngineRunner <sxng-runner.exe>
```

## Interface preview

`preview` serves the product interface in a browser with a simulated launcher host. Titles, artwork, sessions and hardware are synthetic, and nothing is read from or written to the local data directory. Restore the launcher packages in the product checkout first.

```powershell
$env:SXNG_PRODUCT_ROOT = '<product-checkout>'
node "$env:SXNG_PRODUCT_ROOT/UI/SXNG.Tauri/node_modules/vite/bin/vite.js" --config ./kits/launcher-tauri/preview/vite.config.mjs
```

Open `http://127.0.0.1:1437/`. `SXNG_PREVIEW_PORT` selects another port. Query parameters select the state to review and can be combined:

| Parameter | State |
| --- | --- |
| `empty` | First start without titles |
| `norunner` | Engine runner missing |
| `graphite` | Graphite theme |
| `lang=en` | English interface |
| `pad=xbox` | Simulated controller; also `pad=playstation` and `pad=nintendo` |

With a simulated controller, the browser console exposes `previewPad.press(index, value)` and `previewPad.axes(leftX, leftY, rightX, rightY)`, and `previewPad.effects` records the requested vibration.

The preview covers layout and interaction. The native window, file dialogs, folder opening, drag and drop and the runner require the built launcher.
