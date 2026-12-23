# SXNG engine

The Rust workspace implements the runner, PE inspection and compatibility adapters.

```powershell
./dev.ps1 build -Area Engine -Profile Release
./dev.ps1 verify -Area Engine -Profile Release -Suite Guest
./dev.ps1 verify -Area Engine -Profile Release -Suite State
./dev.ps1 verify -Area Engine -Profile Release -Suite Graphics
```

The runner exposes `inspect <image>` for read-only inspection and `run <guest.exe|guest.dll> --state-dir <dir>` for trusted synthetic guests. `session <image> --data-dir <dir> --installation <guid>` prepares the persistent space of an installation and reports its effective configuration; `run` accepts the same options. See [sessions and cache](../docs/SESSIONS.md), [PE inspection](../docs/PE-INSPECTION.md), [EXE protocol](../docs/GUEST-PROTOCOL.md) and [DLL services](../docs/GUEST-EXECUTION.md).

Adapters in `compat/` expose platform-compatible entry points. See [compatibility ABI](../docs/COMPATIBILITY-ABI.md), [D3D12.X](../docs/D3D12X-DEVICE.md), [XMem](../docs/XMEM.md), [XG](../docs/XG-TEXTURES.md), [DirectStorage](../docs/DIRECTSTORAGE.md) and [architecture](../docs/ARCHITECTURE.md). The [verification guide](../docs/VERIFICATION.md) identifies lab suites and evidence requirements.
