# SXNG D3D12 backend laboratory

This kit executes synthetic GPU transfers and a compute dispatch on Windows. `Session` owns the GPU objects for each execution. The kit compiles the HLSL included in this directory.

## Reproduction

From the laboratory root, on Windows x64 with rustup, the MSVC linker and the system D3D12 runtime, run one variant per process.

```powershell
./kits/d3d12-backend/check.ps1
./kits/d3d12-backend/check.ps1 -Warp
./kits/d3d12-backend/check.ps1 -CopyOnly
```

The default variant selects the high-performance DXGI adapter. `-Warp` explicitly requests WARP. `-CopyOnly` isolates the copy benchmark. Hardware selection rejects software adapters. The test requires feature level 12_0, `IDXGIFactory6`, `ID3D12Device5` and `D3DCompiler_47.dll`. Missing capabilities result in a phase-specific diagnostic.

The recipe pins Rust 1.98.1 and `x86_64-pc-windows-msvc`, verifies formatting, runs Clippy with `-D warnings`, and creates a locked Release build. The kit reuses its ignored `target/` directory. The test runs for up to 30 seconds in a dedicated `runs/` directory, which is removed afterward. To benchmark an existing build repeatedly, run `sxng-d3d12-lab.exe --copy`. Validation failures return a nonzero exit code.

| Case | Workload and acceptance criterion |
| --- | --- |
| COPY4M | 10 warmup copies and 100 measured copies of 4,194,304 bytes with one in flight. Little-endian word `j` in iteration `i` is `(j × 0x9E3779B9 mod 2³²) XOR i`. All 110 readbacks must match word for word, and the fence must complete at `i+1`. The final readback checksum is `2251796361248768` as a u64. |
| LIFETIME | Close and reopen a session in the same process. An auxiliary unsignaled fence must time out immediately and complete after a CPU signal. Reject empty copies, unequal lengths and excess capacity. Retry a valid copy and observe fence value 1 for the new queue. |
| DISPATCH | Reject a partial group. Compile `transform.hlsl` with FXC for `cs_5_1`, dispatch 64 groups of 64 threads, and compare 4096 words with the integer transformation in Rust. Expected checksum `8797963071488` and fence 2. |

The timeout case uses a fence without pending GPU work. Actual device removal and blocked GPU submission require separate tests.

## XMem reservation, aliasing and GPU readback

From `lab`, run `./kits/d3d12-backend/check.ps1 -GraphicsMemoryBin $release`, where `$release` is the Release directory containing `d3d12_xs.dll` and `xmem.dll`. The fixture configures four pages and reserves two windows through those DLLs. It creates a synthetic backing section and replaces the placeholders with `MapViewOfFile3`. It verifies 64 KiB in both views before transfer, every readback byte after the fence, and independence of the original view after remapping the second. Successful execution reports `alias=pass remap=pass readback=pass` and fence 1.

DLL symbols remain valid while their modules are loaded. Each `Window` receives a complete page-sized placeholder, preserves its address and restores the placeholder before releasing its reservation. The test process owns the views and backing section. CPU copies and view changes occur on one thread. GPU submission uses a separate upload buffer and waits for the fence before remapping.

## COPY4M timing

`Commands::submit` starts the `Instant` wall clock immediately before resetting the allocator and command list. It records a single UPLOAD-to-READBACK `CopyBufferRegion` on a DIRECT queue, closes, executes, signals and checks completion. Resources, command list, allocator, fence and event are reused. The timer stops after the final fence query. Device creation, input writes, CPU memory access and output validation are outside the timed interval. Percentiles use the sorted item at position `ceil(p × n / 100)`, indexed from 1.

To compare changes, first repeat the same executable and workload in independent processes to measure A/A variation. Then alternate SXNG builds without other GPU workloads. Keep the adapter, driver, Release build, size, warmup and verification of all 110 results consistent. Record synchronization, reuse and additional work. This benchmark measures submission and wait latency for the synthetic copy.

## Windows backend ownership

SXNG uses session-scoped ownership so the backend can close and reopen. This kit uses Microsoft's Windows projections for D3D12 and DXGI.

In the engine, the runner supervises the session. A loaded graphics module owns the device and its COM objects in the guest process. The Xbox compatibility layer resolves guest addresses, states and descriptors into host resources before requesting operations. The shader translator provides bytecode and a validated bindings contract. Synthetic shaders, CPU reference output and timing remain in the laboratory. The queue waits for each operation so the completion latency can be measured.

## FFI and lifetime invariants

- `open_device`, `buffer` and `Commands::new` create and validate COM interfaces. Fields are released when their scope ends even if later initialization fails. `Completion` wraps an auto-reset event in `Owned<HANDLE>`. A session runs on one thread and each submission requires exclusive access.
- `Session::stage`, `write` and `read` operate on subresource zero. Both slice lengths match and fit session capacity. Reservation checks multiplication by four. CPU-to-mapped-memory copies use non-overlapping bytes and require no u32 alignment for the D3D12 pointer. Every successful [Map](https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12resource-map) is paired with Unmap and communicates read and write ranges. CPU writes UPLOAD before submission and reads READBACK after the fence.
- `Commands::submit` retains the list, [allocator](https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12commandallocator-reset), resources and PSO until completion. `Completion::finish` limits the event wait to 5000 ms, checks the final value and treats [UINT64_MAX as device loss](https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12fence-getcompletedvalue). A submission failure invalidates the queue. If the list has already executed and retirement remains unconfirmed, [RemoveDevice](https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12device5-removedevice) runs before resource release. This assumes the kit runs in an isolated process.
- `Kernel::compile` limits input to the included source. `bytes` borrows the blob data while its owner is alive. The resulting DXBC includes the [UAV(u0) root signature](https://learn.microsoft.com/en-us/windows/win32/direct3d12/specifying-root-signatures-in-hlsl). `Session::dispatch` accepts complete groups within the D3D12 limit. Every thread touches its own word. The DEFAULT buffer starts in COMMON, promotes into COPY_DEST for the first copy and `transition` records [barriers](https://learn.microsoft.com/en-us/windows/win32/direct3d12/using-resource-barriers-to-synchronize-resource-states-in-direct3d-12) to UNORDERED_ACCESS and COPY_SOURCE. The active union member is Transition. Its cloned COM reference in the ManuallyDrop field is released once after recording each barrier.
