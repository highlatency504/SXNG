# Verification

The product checkout builds with the pinned Rust toolchain, .NET SDK and Windows x64 requirements listed in the [README](../README.md). Synthetic test sources and reproducible recipes are versioned separately on the `lab` branch. Clone it once as a sibling or set `SXNG_LAB_ROOT` to an existing lab checkout. Build outputs, generated fixtures, user data and local results remain untracked.

```powershell
./dev.ps1 verify
./dev.ps1 verify -Area Engine -Profile Release -Suite Guest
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

## Graphics verification

The Graphics suite covers the supported compatibility ABI and XMem, XG and D3D12 operations. The lab [compatibility ABI kit](https://github.com/highlatency504/SXNG/tree/lab/kits/compat-abi) and [D3D12 backend kit](https://github.com/highlatency504/SXNG/tree/lab/kits/d3d12-backend) document focused recipes and hardware prerequisites. Record skipped GPU cases explicitly.

## Evidence

Report tested product and lab revisions, exact commands, compiler and platform versions, test IDs, observed outcome and limitations. A build or empty test invocation should be reported as such. For performance work, use equivalent synthetic input and compare A/A variance before A/B measurement; capture output correctness, frame timing or operation latency, memory, warmup and cache state as applicable.

Use a separate temporary directory per run. Retain the minimum source and recipe needed for reproduction and remove generated artifacts after recording the result. Review staged paths and file content before committing.
