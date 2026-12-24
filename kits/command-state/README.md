# Command state laboratory

Run from the lab checkout with the corresponding product checkout and its pinned Rust toolchain installed.

```powershell
./kits/command-state/check.ps1 -SxngRoot <path-to-product-checkout>
```

The kit checks formatting, compiles the product component and synthetic test harness independently with Clippy warnings treated as errors, and runs deterministic tests. Reusable binaries remain under the product engine's ignored target directory.

The tests cover resource and texture state, allocator generation and list lifetime, copy/compute ordering, split and alias barriers, transitive queue waits, UAV and cache synchronization, enhanced layouts and buffer ranges, readback producer selection, private fence and ticket invalidation, and CPU publication gating. The tests use no GPU or external content.

## Hardware readback and memory publication

Build the matching product Release DLLs, then run `python -B kits/compat-abi/check_gpu_readback.py <release-dll-directory>` with a hardware adapter available. The four cases dispatch changing shader patterns, read them back on one queue and on separate compute and copy queues, and compare every byte. The two publication cases capture mapped XMem before submission, check that bytes remain unchanged while the producer is gated, publish disjoint staged spans after the native fence, and reject a captured range after an intervening replacement and restoration of its mapping. The harness explicitly performs publication using the host XMem API; automatic queue-managed publication requires a separate integration test.
