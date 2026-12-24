# Tauri launcher checks

Run the Windows x64 checks against the matching product checkout with Rust 1.98.1 on PATH.

```powershell
./kits/launcher-tauri/check.ps1 -ProductRoot <product-checkout>
```

The check uses temporary catalogs and copies of its own synthetic executable. It validates manifest discovery, stable catalog identities and favorites, legacy schema and settings, isolated title profiles, malformed data preservation, concurrent writers, runner inspection response validation, success, failure, cancellation, shutdown and history recovery. The synthetic runner exercises the launcher process contract without loading any external software.

Pass the actual runner from the matching product build to exercise the inspection response, installation preparation, synthetic native guest protocol, identified terminal event, saved output, cancellation and guest process teardown as well.

```powershell
./kits/launcher-tauri/check.ps1 -ProductRoot <product-checkout> -EngineRunner <sxng-runner.exe>
```
