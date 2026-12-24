# SXNG architecture

SXNG provides an x64 compatibility environment for Xbox Series software on Windows. The engine is written in Rust and the Tauri launcher uses Svelte and TypeScript with Rust application services. Native adapters expose the guest ABI. The runner owns session execution, capability discovery and lifecycle.

```mermaid
flowchart TD
  UI[Tauri / Svelte launcher] --> RUN[Session runner]
  RUN --> PE[PE validation]
  RUN --> S[Session management]
  S --> HLE[Compatibility adapters]
  HLE --> M[Memory and storage]
  HLE --> G[Graphics translation]
  HLE --> A[Audio and input]
  G --> SH[Shader translation]
  G --> D[Windows D3D12]
```

## Component boundaries

| Component | Responsibility |
| --- | --- |
| `UI/SXNG.Tauri/src` | Library and session presentation, user preferences and navigation. |
| `UI/SXNG.Tauri/core` | Local catalog, preferences and runner supervision. |
| `UI/SXNG.Tauri/src-tauri` | Local native window and typed IPC. |
| `UI/SXNG.Library` and `UI/SXNG.Launcher` | Existing WinUI client and catalog backend during integration. |
| `Engine/src` | Read-only PE parsing and reusable engine contracts. |
| `sxng-runner` | Native guest loading, protocol negotiation, diagnostics and resource teardown. |
| `Engine/compat` | Guest ABI validation, translation and ownership of host resources. |

The PE parser is independent of graphics, storage and UI. The UI starts the runner through an explicit process boundary and consumes its versioned JSON output. Runtime F10 controls are an engine-side native overlay, with D3D12 rendering planned for integration with the runtime. Compatibility adapters expose Windows x64 entry points; guest-specific ABI structures are translated before host APIs are invoked. Keep native pointers and unsafe operations close to the boundary and document their lifetime, alignment, ownership and threading assumptions.

## Sessions and configuration

Resolve capabilities and typed effective configuration once per session. Scope session data, handles and pending operations to their owner. Separate immutable installation identity from mutable preferences and session state. Errors record their subsystem and phase; unsupported operations return a consistent explicit result. Teardown must preserve lifetime order across threads, buffers and host resources.

Persistent derived data should include format and implementation version, input identity, relevant capabilities and configuration. Publishing a cache entry must be atomic, reject mismatched inputs and tolerate concurrent conversion, interruption and retry. Independent keys should proceed concurrently.

## Graphics

The graphics backend preserves a distinct guest object model over D3D12. Develop and validate resource layouts, descriptor semantics, queue ordering, shaders, pipeline construction and presentation separately. An integrated frame must be reproducible with a synthetic guest. Synchronization and visibility are explicit contracts across CPU and GPU memory.

See [engine language](ENGINE-LANGUAGE.md), [compatibility ABI](COMPATIBILITY-ABI.md), [D3D12.X](D3D12X-DEVICE.md), [XG layouts](XG-TEXTURES.md), [XMem](XMEM.md), [verification](VERIFICATION.md) and [roadmap](ROADMAP.md).
