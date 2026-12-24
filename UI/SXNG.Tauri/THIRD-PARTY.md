# Tauri launcher components

The launcher is independently implemented under the project's MIT license. The pinned development and runtime dependency graphs are kept in [Cargo.lock](Cargo.lock) and [pnpm-lock.yaml](pnpm-lock.yaml). The named components below are restored from their upstream Rust or npm packages with no local modifications.

| Component | Locked direct version | Declared license |
| --- | --- | --- |
| [Tauri](https://crates.io/crates/tauri) | 2.13.1 | Apache-2.0 OR MIT |
| [tauri-build](https://crates.io/crates/tauri-build) | 2.8.1 | Apache-2.0 OR MIT |
| [Tauri dialog](https://crates.io/crates/tauri-plugin-dialog) | 2.9.0 | Apache-2.0 OR MIT |
| [Tauri opener](https://crates.io/crates/tauri-plugin-opener) | 2.7.3 | Apache-2.0 OR MIT |
| [Tauri single instance](https://crates.io/crates/tauri-plugin-single-instance) | 2.5.5 | Apache-2.0 OR MIT |
| [Tauri JavaScript API](https://www.npmjs.com/package/@tauri-apps/api) | 2.13.0 | Apache-2.0 OR MIT |
| [Tauri CLI](https://www.npmjs.com/package/@tauri-apps/cli) | 2.13.1 | Apache-2.0 OR MIT |
| [Tauri dialog JavaScript API](https://www.npmjs.com/package/@tauri-apps/plugin-dialog) | 2.9.0 | MIT OR Apache-2.0 |
| [Svelte](https://www.npmjs.com/package/svelte) | 5.63.0 | MIT |
| [Vite](https://www.npmjs.com/package/vite), [Svelte Vite plugin](https://www.npmjs.com/package/@sveltejs/vite-plugin-svelte) | 8.4.5, 7.4.0 | MIT |
| [svelte-check](https://www.npmjs.com/package/svelte-check) | 4.8.2 | MIT |
| [TypeScript](https://www.npmjs.com/package/typescript) | 5.9.3 | Apache-2.0 |
| [Saira](https://www.npmjs.com/package/@fontsource-variable/saira), [Archivo](https://www.npmjs.com/package/@fontsource-variable/archivo) variable fonts | 5.3.1 | OFL-1.1 |
| [Phosphor Icons](https://www.npmjs.com/package/@phosphor-icons/core) | 2.1.1 | MIT |
| [base64](https://crates.io/crates/base64), [chrono](https://crates.io/crates/chrono), [roxmltree](https://crates.io/crates/roxmltree) | 0.22.1, 0.4.46, 0.21.3 | MIT OR Apache-2.0 |
| [serde](https://crates.io/crates/serde), [serde_json](https://crates.io/crates/serde_json) | 1.0.230, 1.0.157 | MIT OR Apache-2.0 |
| [tempfile](https://crates.io/crates/tempfile), [uuid](https://crates.io/crates/uuid) | 3.27.0, 1.30.0 | MIT OR Apache-2.0 |
| [windows](https://crates.io/crates/windows), [windows-sys](https://crates.io/crates/windows-sys) | 0.62.2, 0.61.2 | MIT OR Apache-2.0 |

Windows uses the system WebView2 runtime via Tauri/Wry and its locked webview2-com 0.39.1 bindings (MIT). The development build uses the installed runtime. No fixed WebView2 distribution is bundled.

Saira and Archivo are embedded as unmodified WOFF2 subsets from the Fontsource packages. The SIL Open Font License allows bundling them with software under other terms, keeps the fonts themselves under the OFL and requires its text and copyright notice in every copy. Settings opens the exact license texts of the fonts, the icons, Svelte and Tauri, which are compiled from the locked packages.

The transitive package sources contain their exact original license texts, copyright notices and any required attributions. Before distributing an installer or archive, enumerate the actual Windows x64 runtime contents and collect the applicable notices, including the bundled JavaScript and statically linked Rust packages. Follow the [release checklist](../../docs/RELEASES.md). The wordmark is live text set in Saira and follows the shape of the existing SXNG artwork. The application icon is existing SXNG artwork credited in [CREDITS.md](../../CREDITS.md).
