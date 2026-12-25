# Command state laboratory

Run from the lab checkout with the corresponding product checkout and its pinned Rust toolchain installed.

```powershell
./kits/command-state/check.ps1 -SxngRoot <path-to-product-checkout>
```

The kit checks formatting, compiles the product component and synthetic test harness independently with Clippy warnings treated as errors, and runs deterministic tests. Reusable binaries remain under the product engine's ignored target directory.

The tests cover resource and texture state, allocator generation and list lifetime, copy/compute ordering, split and alias barriers, transitive queue waits, UAV and cache synchronization, enhanced layouts and buffer ranges, readback producer selection, private fence and ticket invalidation, and CPU publication gating. The tests use no GPU or external content.

## Hardware readback and memory publication

Build the matching product Release DLLs, then run `python -B kits/compat-abi/check_gpu_readback.py <release-dll-directory>` with a hardware adapter available. The suite compares shader readbacks on one queue and across compute and copy queues. It exercises explicit XMem publication, queue-managed writeback and address-backed shader reads, including rejection after an intervening replacement and restoration of a mapping.

The completion-write cases hold the native queue behind a fence, then verify literal publication in list order to mapped and private XMem. A separate case resolves 65 timestamp writes across two query heaps and checks every value against native queries recorded before and after the writes. Guard bytes around the destination must stay unchanged.
