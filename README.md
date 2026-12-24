# SXNG Laboratory

This branch contains test sources and reproducible development recipes. Set `SXNG_LAB_ROOT` to the laboratory checkout path from the product checkout. The default is `../SXNG-Lab`. Run `dev.ps1 status` from the product root to confirm both revisions and pending changes.

| Suite | Coverage |
| --- | --- |
| Metadata | Roadmap automation and a simulated API. |
| Guest | PE inspection and execution of synthetic guests. |
| State | Installation spaces, effective configuration, service catalog and conversion cache. |
| Library | Local catalogue and import of synthetic files. |
| Graphics | Graphics ABI, XMem, descriptors, texture layouts, resource copies and GPU compute. |

From the product root, run `./dev.ps1 verify -Area Engine -Profile Release -Suite Graphics` to build and test the engine. Use `-Suite Guest` for the loader, `-Suite State` for sessions and the cache, and `./dev.ps1 verify -Area Launcher -Suite Library` for the library catalogue. The suites require Windows x64 and the tools listed in the product documentation.

## Independent tests

- Run `node --test automation/roadmap.test.mjs` to check the roadmap fixtures. Set `SXNG_ROOT` to the product checkout when it is not named SXNG or is not in a sibling directory.
- `automation/workflow.check.ps1` accepts `-SxngRoot` and verifies the development workflow with synthetic guests and tools.
- Run `python -B experiments/cache_concurrency.py` to reproduce the cache concurrency test.
- The [D3D12 backend](kits/d3d12-backend/) and [64 KiB pages](kits/physical-pages/) kits exercise isolated engine capabilities using synthetic data.
- `kits/session-state` runs synthetic guests against temporary installations and builds `cache.rs` and `space.rs` against the product engine. It covers simultaneous processes, interrupted writers, damaged entries and rejected publication.
- The [storage kit](kits/storage/) checks DirectStorage queues, decompression, cancellation and budgets with generated files.
- `kits/compat-abi` contains the synthetic ABI and subsystem regression tests used by the Graphics suite.

Use a separate temporary directory for each test run and remove it after recording the result. Reuse build intermediates for each kit. Keep external binaries, runtime data, detailed test reports, captures and caches outside Git.

SXNG's own test sources are distributed under the [MIT license](LICENSE). Dependencies retain their original licenses and notices.
