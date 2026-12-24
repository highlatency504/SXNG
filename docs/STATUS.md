# Development status

SXNG is in early development. Consult the [roadmap](ROADMAP.md) and open issues for current tasks and dependencies.

| Area | Capability |
| --- | --- |
| Launcher | Local catalog import, persistence, PE inspection and controller navigation. |
| Engine | PE32+ validation, supervised native EXE protocol, native DLL guest ABI and session services. |
| Sessions | Per-installation spaces, title build tracking, typed effective configuration, service catalog and a versioned conversion cache. |
| Memory | CPU allocation, address-space configuration, physical page identifiers and CPU aliasing in the supported subset. |
| Graphics | Experimental D3D12.X device, command operations, descriptor heaps, buffer copies, compute and XG texture layout. |
| Storage | DirectStorage factory and read-only file ownership; request queues remain in development. [Transactional saves](SAVES.md) are available as a library and are not yet exposed to guests. |

The launcher Play action, full shader translation, rendering, presentation and integrated runtime services remain roadmap work. Compatibility is determined by reproducible, capability-specific verification. See the [verification guide](VERIFICATION.md) for current commands and the relevant kit documentation.
