# SXNG structure builder inputs

This kit verifies the inputs a guest gives to an acceleration structure builder: description layouts, malformed data, size queries, address ranges and batches. It drives `Engine/compat/raytracing` through the [ray tracing contract](https://github.com/highlatency504/SXNG/blob/main/docs/RAYTRACING.md) with synthetic data. The [ray tracing kit](../raytracing) covers traced scenes and structure lifetime.

The reference is the public [DirectX Raytracing specification](https://microsoft.github.io/DirectX-Specs/d3d/Raytracing.html). `oracle.rs` restates its input rules independently of the product.

## Reproduction

From the laboratory root, on Windows x64 with rustup, the MSVC linker, the Windows SDK shader compiler and a D3D12 device:

```powershell
./kits/advanced-builder/check.ps1 -SxngRoot ../SXNG -Warp
```

Without `-Warp` the kit uses the high-performance hardware adapter. The script checks formatting, runs Clippy with `-D warnings`, builds with the product toolchain and the locked dependencies, and returns a nonzero exit code on any failure.

## Cases

| Case | Acceptance criterion |
| --- | --- |
| A01 | Descriptions written byte by byte at their documented offsets give the same build for arrays and pointer arrays. They end at an inaccessible page, so a longer read faults. Malformed pointers, layouts, types and counts return their error. An excessive count is refused before any description is read. Strides use the low 32 bits of their field. |
| A02 | 40,000 generated inputs are checked on tiers 1.0 and 1.1. A build is accepted only when it breaks no reference rule, and each error belongs to a broken rule. Accepted builds translate exactly the ranges of the reference. |
| A03 | For 13 vertex formats, box strides, index formats and transforms, a range that ends at the last readable byte is accepted and one byte less is refused. Vertex formats with an ignored fourth component read 6 or 3 bytes. |
| A04 | A top level resolves bottom levels recorded earlier in its batch. Copies and updates that partly overlap their source are refused. An update keeps the size of its source and the structure packed after it. An update without allow update is the last one. |
| A05 | Size queries equal a direct host query and do not change when addresses are still null or unaligned. Sizes do not shrink as counts grow. Malformed builds are refused, and a host without ray tracing returns zero sizes. |
| A06 | Vertices of 12, 6 and 3 bytes, a stride with its high half set and three boxes with stride 0 are built from buffers of their exact size. 64 inline rays each match the reference. Invalid destination, scratch and source addresses are refused before recording. |

## Results

On Windows 11 x64 with Rust 1.98.1 and DXC from Windows SDK 10.0.26100, all six cases passed on WARP and on an NVIDIA GeForce RTX 4060, both reporting tier 1.1. WARP reports an update scratch size of zero for builds that allow updates.

Console-specific geometry formats and the layout of the console's batch descriptions are not covered.
