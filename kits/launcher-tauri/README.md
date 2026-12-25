# Tauri launcher checks

Run the Windows x64 checks against the matching product checkout with Rust 1.98.1 on PATH.

```powershell
./kits/launcher-tauri/check.ps1 -ProductRoot <product-checkout>
```

The check uses temporary catalogs and copies of its own synthetic executable. It validates manifest discovery, stable catalog identities and favorites, remembered launch confirmations, removal, the list of removed titles and identity recovery, legacy schema and settings, recovery from damaged settings, library view preferences, isolated title profiles, control and engine presets with their assignment, resolution order and file exchange, the control preset passed to each session, watched library folders, play totals that outlive a cleared history, storage measurement and removal by installation without following links, save copies with their restore, automatic limit and refusal during a session, the copy made before a session, the message for busy data, the host system report, malformed data preservation, concurrent writers, runner inspection response validation, success, failure, cancellation, shutdown and history recovery. The synthetic runner exercises the launcher process contract without loading any external software.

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
| `damaged` | Damaged settings at startup |
| `lang=en` | English interface |
| `accent=pink` | Accent color; also `aqua`, `blue`, `violet`, `orange`, `lime` and `artwork` |
| `scale=130` | Interface size in percent |
| `trusted` | Three titles that start without asking |
| `slow` | Slow first settings write, with every write kept in `previewWrites` |
| `pad=xbox` | Simulated controller; also `pad=playstation` and `pad=nintendo` |

With a simulated controller, the browser console exposes `previewPad.press(index, value)` and `previewPad.axes(leftX, leftY, rightX, rightY)`, and `previewPad.effects` records the requested vibration.

### Interface checks

```powershell
$env:SXNG_PRODUCT_ROOT = '<product-checkout>'
node --test ./kits/launcher-tauri/preview/check.mjs
```

The checks serve the preview on port 1438 and drive an installed Edge or Chrome without a window and with a temporary profile. They visit every page from 760 by 560 to 1920 by 1080 at several interface sizes, with a pointer and in controller mode, and report content outside the window, clipped content and overlapping controls. They also cover the home shelves, a remembered launch confirmation, the session limit control, the settings search, a jump to every setting in the catalog, resets with undo, the order of fast settings writes, layout changes with the interface size, the contrast of every accent, save copies, a restored title, translated failures, a Spanish sentence for every launcher error and the damaged settings notice. `SXNG_BROWSER` selects another Chromium browser, `SXNG_PREVIEW_CHECK_PORT` another port, and `SXNG_PREVIEW_CAPTURES` a directory for screenshots.

The preview covers layout and interaction. The native window, file dialogs, folder opening, drag and drop and the runner require the built launcher.
