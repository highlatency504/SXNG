# SXNG presentation laboratory

This kit drives `sxng_presentation.dll` through its exported ABI with a synthetic D3D12 device, queue and textures. It verifies frame output, window lifecycle, synchronization, phase diagnostics and recovery. The contract is described in the product [presentation document](https://github.com/highlatency504/SXNG/blob/main/docs/PRESENTATION.md).

## Reproduction

From the laboratory root, on Windows x64 with an interactive desktop, rustup, the MSVC linker and the system D3D12 runtime, build the product engine and pass its Release directory:

```powershell
./kits/presentation/check.ps1 -PresentationBin $release -Warp
./kits/presentation/check.ps1 -PresentationBin $release
```

`-Warp` selects the WARP adapter. Without it, the kit selects the high-performance hardware adapter and rejects software adapters. The recipe pins Rust 1.98.1, checks formatting, runs Clippy with `-D warnings`, makes a locked Release build and runs the probe for up to 60 seconds in a dedicated `runs/` directory that is removed afterward. A failed case returns a nonzero exit code and names the case, result and diagnostic.

## Cases

All textures are generated in the kit. The BGRA pattern stores `(7x + s, 13y + 3s, (x xor y) + 5s, 255)` per pixel for seed `s`; bytes wrap modulo 256. The clear color is opaque magenta.

| Case | Workload and acceptance criterion |
| --- | --- |
| P01 | A 320×200 window and a two-buffer B8G8R8A8 presenter. A 256×160 source in PIXEL_SHADER_RESOURCE appears at the origin and every remaining pixel is the clear color. A 400×260 source in COMMON is clipped to 320×200. The first frame reports frame 1 and fence 1. |
| P02 | The window client area measures 320×200, and `PrintWindow` with full-content rendering returns the presented pixels after composition. The case reports `skip` only when the system cannot capture the window. |
| P03 | 120 frames alternate between two sources. Each fence increases by one and equals the frame count. Each source holds exactly one presenter reference before `WaitIdle` and none after it. |
| P04 | A 480×270 client resize produces a `Resized` event. The next frame resizes the buffers, reports `resized`, keeps the fence sequence and presents exact pixels. |
| P05 | Minimizing produces `Minimized`; a frame returns `S_FALSE` with status `Skipped` and does not advance the fence. Restoring produces `Restored` with the previous size and presents without resizing. |
| P06 | `WM_CLOSE` produces `CloseRequested` and keeps the window. Destroying the window with an attached presenter returns `HRESULT_FROM_WIN32(ERROR_BUSY)`. Destroying the presenter releases every source reference, after which the window is destroyed. |
| P07 | Invalid window and presenter descriptors, a compute queue, an incompatible source format, a short capture buffer, an unknown request version and a non-resource object each return the documented HRESULT and phase. The presenter remains usable afterward. |
| P08 | With the format set to follow the source and the buffer size taken from the source, the chain changes B8G8R8A8 → R16G16B16A16_FLOAT → B8G8R8A8 with exact contents, and a window resize keeps the source size. Conflicting tearing flags are rejected. It also reports the duration of 240 unsynchronized present calls. |
| P09 | After `ID3D12Device5::RemoveDevice`, presentation returns a device-loss HRESULT with phase `Device`, `lost = 1`, the removal reason and frame 1. The same error is repeated, and wait and destruction succeed. |
| P10 | A new device and presenter attached to the same window present exact pixels from frame 1 and fence 1. |
| P11 | A 256×144 window and a three-buffer presenter with sync interval 1 present 30 warmup frames and 240 measured frames. Every present succeeds and the fence advances by one per frame. The median interval between present returns must be at least 1 ms, which shows the chain waits for vertical blank. The case reports pacing percentiles and stutter. |

## Measurement

`COST` reports the sorted 50th and 99th percentiles and the maximum wall-clock duration of `SxngPresenterPresent` for a 256×144 source with sync interval 0, including copy recording, submission and `Present`. Percentiles use the item at position `ceil(p × n / 100)`, indexed from 1. Compare builds only on the same adapter, driver and desktop configuration, after measuring A/A variation in separate processes.

`P11` reports pacing: the nearest-rank 50th, 95th and 99th percentiles and the maximum of the intervals between consecutive present returns. It also reports stutter as defined by the performance measurement contract: after 8 intervals, an interval more than twice the median of up to 32 preceding intervals and at least 4 ms above it. The median interval follows the display refresh period.

Windows 11 x64, Rust 1.98.1, a 165 Hz desktop, WARP: P01 to P11 passed. `COST` p50 was 119 µs and p99 2.8 ms. `P11` p50 was 6.06 ms, p99 6.24 ms, maximum 6.29 ms, with no stutter.

## Limitations

The kit requires an interactive desktop for windowing and composition. Device removal is simulated with `RemoveDevice` on a device created by the kit; driver resets and hangs require separate tests. Fullscreen, HDR color spaces, scaling filters and multiple planes are outside this kit.
