# Verification

The product checkout builds with the pinned Rust toolchain, .NET SDK and Windows x64 requirements listed in the [README](../README.md). Synthetic test sources and reproducible recipes are versioned separately on the `lab` branch. Clone it once as a sibling or set `SXNG_LAB_ROOT` to an existing lab checkout. Build outputs, generated fixtures, user data and local results remain untracked.

```powershell
./dev.ps1 verify
./dev.ps1 verify -Area Engine -Profile Release -Suite Guest
./dev.ps1 verify -Area Engine -Profile Release -Suite State
./dev.ps1 verify -Area Engine -Profile Release -Suite Graphics
./dev.ps1 verify -Area Launcher -Suite Library
./dev.ps1 verify -Suite Metadata
```

## Guest and PE acceptance

| Case | Expected result |
| --- | --- |
| L01 | Valid synthetic PE headers, imports and TLS match the fixture; original hash is preserved. |
| L02 | Truncated and incompatible images return structural errors without execution. |
| L03 | DLL and EXE guests receive a real session clock response and report correct execution PIDs. |
| L04 | Native initialization order, entry and exit code match the fixture. |
| L05 | Missing exports, unknown capabilities and unsupported negotiation versions fail explicitly. |
| L06 | Main and worker TLS remain distinct; threads terminate and join. |
| L07 | Session file creation, read and write preserve bytes and reject invalid access. |
| L08 | Failure, deadlines and retry preserve state and resource ownership. |
| L09 | Independent runs and cleanup preserve state isolation. |

## Sessions and cache

The State suite builds the synthetic EXE guest, runs the runner against temporary data directories, then builds the lab [session state kit](https://github.com/highlatency504/SXNG/tree/lab/kits/session-state) against `Engine/`. It needs Python 3, MSVC x64 and the pinned Rust toolchain. See the [contract](SESSIONS.md).

| Case | Expected result |
| --- | --- |
| S01 | Two installations run concurrently and keep distinct saves, cache, logs and reports. |
| S02 | A title update reports the previous build and preserves saves, settings and cache bytes. |
| S03 | The installation record is versioned, is not rewritten without a change, and is preserved when rejected. |
| S04 | A second session on one installation is refused until the owning process ends, including forced termination. |
| S05, S06 | Settings layers report origin and fallback; unreadable settings stop the session and are preserved. |
| S07, S08 | Invalid arguments, images and data roots leave no state behind. |
| S09 | Junctions in managed directories are rejected without writing to their targets. |
| S10, S11 | The catalog matches the guest contract, and the configured deadline applies to the guest. |
| S12 | An unusable cache directory is reported and does not stop the session. |
| Space | Simultaneous opens have one owner, and terminated writers leave a valid record. |
| Cache | One conversion per key in a process, handover after an error or panic, repair of damaged entries, failed publication and simultaneous processes. |

## Graphics verification

The Graphics suite covers the supported compatibility ABI and XMem, XG and D3D12 operations. The lab [compatibility ABI kit](https://github.com/highlatency504/SXNG/tree/lab/kits/compat-abi) and [D3D12 backend kit](https://github.com/highlatency504/SXNG/tree/lab/kits/d3d12-backend) document focused recipes and hardware prerequisites. Record skipped GPU cases explicitly.

## Evidence

Report tested product and lab revisions, exact commands, compiler and platform versions, test IDs, observed outcome and limitations. A build or empty test invocation should be reported as such. For performance work, use equivalent synthetic input and compare A/A variance before A/B measurement; capture output correctness, frame timing or operation latency, memory, warmup and cache state as applicable.

Use a separate temporary directory per run. Retain the minimum source and recipe needed for reproduction and remove generated artifacts after recording the result. Review staged paths and file content before committing.
