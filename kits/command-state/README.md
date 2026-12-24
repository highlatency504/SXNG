# Command state laboratory

Run from the lab checkout with the corresponding product checkout and its pinned Rust toolchain installed.

```powershell
./kits/command-state/check.ps1 -SxngRoot <path-to-product-checkout>
```

The kit checks formatting, compiles the product component and synthetic test harness independently with Clippy warnings treated as errors, and runs deterministic tests. Reusable binaries remain under the product engine's ignored target directory.

The tests cover resource and texture state, allocator generation and list lifetime, copy/compute ordering, split and alias barriers, transitive queue waits, UAV and cache synchronization, enhanced layouts and buffer ranges, and readback producer selection, private fence and ticket invalidation. The tests use no GPU, protected data or externally supplied executable.
