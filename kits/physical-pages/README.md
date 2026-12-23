# 64 KiB pages on Windows x64

This standalone SXNG prototype uses a 4 MiB anonymous section and synthetic data in one process and thread. Each logical page identifies an offset in the section. The experiment measures CPU view remapping.

## Reproduction

From the laboratory root, on Windows x64 with MSVC, rustup, Rust 1.98.1, rustfmt and Clippy, run once per attempt.

```powershell
./kits/physical-pages/check.ps1
```

The script verifies formatting, runs Clippy with `-D warnings`, and executes the locked Release build for `x86_64-pc-windows-msvc`. The kit reuses its ignored `target/` directory. The test operates in memory and writes its results to standard output. Successful execution prints `PASS` followed by six rows in nanoseconds and exits with code zero.

## What it verifies

- `section` gives `OwnedHandle` sole ownership of a pagefile-backed read-write section. `Window::reserve` reserves up to 64 contiguous pages in the process. Each `Slot` owns one complete, 64 KiB-aligned fragment. Grouped mappings combine consecutive ascending page indices. [CreateFileMappingW](https://learn.microsoft.com/en-us/windows/win32/api/memoryapi/nf-memoryapi-createfilemappingw) · [VirtualAlloc2](https://learn.microsoft.com/en-us/windows/win32/api/memoryapi/nf-memoryapi-virtualalloc2) · [VirtualFree](https://learn.microsoft.com/en-us/windows/win32/api/memoryapi/nf-memoryapi-virtualfree)
- `Window::map` replaces each reservation with a view at the same address and length. The exclusive window borrow prevents remapping while a `View` is live. `View::byte` bounds the index and offset. Volatile byte accesses in `read`, `write` and `validate_order` use raw pointers to shared data. The test covers bidirectional writes, page boundaries, two aliases of one page and independence of adjacent pages. [MapViewOfFile3](https://learn.microsoft.com/en-us/windows/win32/api/memoryapi/nf-memoryapi-mapviewoffile3)
- `verify` causes a native failure by requesting a second range beyond the section. `View::drop` restores the already mapped prefix in reverse order. `state` inspects addresses with `VirtualQuery`. The fixture verifies the other view, remaps different pages at the same address, closes the section handle while both views are live, and verifies that their data remains visible. `Slot::drop` releases each reservation during window destruction. The test checks `MEM_FREE`. [UnmapViewOfFile2](https://learn.microsoft.com/en-us/windows/win32/api/memoryapi/nf-memoryapi-unmapviewoffile2)

The test fails if Windows rejects cleanup. Recovery from cleanup failures, concurrent access, individual page identifier release and partial changes to a live range require separate verification.

## Benchmark protocol

The experiment alternates variants, discards 50 warmup iterations and measures 500 iterations per variant using `Instant`. Percentiles use nearest rank. Each process reuses the prefaulted section and split reservations. A marker on each page is checked between the two timers. Planning, reservation, splitting and marker verification are outside the measured intervals.

| Order | Individual views | Grouped views |
| --- | ---: | ---: |
| Ascending | 64 | 1 |
| Eight ascending ranges in reverse order | 64 | 8 |
| Descending | 64 | 64 |

Repeat with independent processes. Compare median and p99 mapping and unmapping latencies under comparable host load. These measurements describe the synthetic CPU view operation.

## D3D12 integration boundary

The prototype uses Win32 virtual memory APIs and shared sections. Grouped views reduce system calls when backing offsets are consecutive.

The graphics backend separates guest page identifiers, CPU addresses, and GPU resources, heaps and addresses. Reserved resources can use [UpdateTileMappings](https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12commandqueue-updatetilemappings) to associate resource regions with heap pages. Verify readback bytes, apply [aliasing barriers](https://learn.microsoft.com/en-us/windows/win32/direct3d12/using-resource-barriers-to-synchronize-resource-states-in-direct3d-12) when changing overlapping resources, and wait for [queue fences](https://learn.microsoft.com/en-us/windows/win32/direct3d12/user-mode-heap-synchronization) before recycling memory. Device [UMA and cache-coherence features](https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ns-d3d12-d3d12_feature_data_architecture1) inform the host-specific resource model.
