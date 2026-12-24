# SXNG ray tracing laboratory

This kit verifies the [ray tracing contract](https://github.com/highlatency504/SXNG/blob/main/docs/RAYTRACING.md) of `Engine/compat/raytracing`. A driver simulates guest GPU addresses, builds bottom- and top-level structures through the product crate, traces rays with an inline ray query compute shader and compares every result with a CPU reference.

## Reproduction

From the laboratory root, on Windows x64 with rustup, the MSVC linker, the Windows SDK shader compiler and a D3D12 device:

```powershell
./kits/raytracing/check.ps1 -SxngRoot ../SXNG
./kits/raytracing/check.ps1 -SxngRoot ../SXNG -Warp
```

The script compiles the `main` and `boxes_main` entries of `trace.hlsl` with the newest Windows SDK `dxc.exe` (`-Dxc` selects another) for `cs_6_5`, generates a Cargo manifest from `Cargo.toml.in` with the product path, checks formatting, runs Clippy with `-D warnings` and builds with the product toolchain and the locked dependencies in the ignored `target/` directory. The driver runs for up to 120 seconds in a `runs/` directory that is removed afterward. It prints one line per case and returns a nonzero exit code on any failure. The default variant uses the high-performance hardware adapter; `-Warp` uses WARP.

## Cases

| Case | Workload and acceptance criterion |
| --- | --- |
| P01 | Format, build flag, geometry flag, alignment and limit constants match the Windows headers; the instance description has the header size and round-trips; the input reader returns the same build for array and pointer-array geometry layouts and refuses pointer-array instances, unknown types and null inputs. |
| P02 | 20 invalid builds return their documented error. Resolution translates addresses and reports an unmapped vertex range. Registry rules: block alignment and overlap, placement alignment, range and size, update source and flags, replacement of overlapping structures, copies, instance rewriting to host and inactive addresses, and release retained by a top level and by a fence. |
| P03 | Two bottom levels (an indexed quad; a transformed triangle plus a second triangle) and five instances at different depths. 192 parallel rays traced with `RayQuery<RAY_FLAG_FORCE_OPAQUE>` and mask `0xFD` give 70 hits and 122 misses. Hit flags, instance IDs, instance, geometry and primitive indices are exact; ray `t` is within 1e-4 and barycentrics within 1e-3 of the reference. The reference rejects grids with a ray within 1e-3 of a triangle edge or two hits at the same distance. |
| P04 | An instance naming an unknown address is redirected to the inactive structure with mask 0 and an instance with mask `0x02` is excluded. Without both, they would be the closest hit for 30 rays each. |
| P05 | The bottom block is released while a top level holds it, then the top and copy blocks while a trace is in flight. All three host buffers remain until the fence completes, the trace result is unchanged, and all are released after `complete`. |
| P06 | A clone copy of the quad replaces one instance's structure, and the pair is updated in place after one triangle moves. The rebuilt scene matches the moved reference; four rays change. |
| P07 | Tiers map to their features; missing features return `E_NOTIMPL`. |
| P09 | The quad's compacted size is emitted on the GPU, read back and used to compact it into another block; the scene rebuilt over the compacted copy gives the P03 results. Compacting the pair, built without allow compaction, is refused. |
| P11 | The five instance descriptions are placed in guest GPU memory, rewritten by the product's compute pass over the bottom table and compared byte for byte with the CPU rewrite; the top level built from the GPU result gives the P03 results. |
| P10 | A bottom level of two procedural boxes in two instances. The `boxes_main` entry intersects each candidate box along the ray and commits procedural hits; 28 hits and 164 misses match the CPU reference with exact instance and primitive indices and `t` within 1e-4. |
| P08 | Reports the host tier. A forced unsupported tier returns zero prebuild sizes and refuses builds; without inline queries the trace cases are skipped with an explicit result. |

## Scene and address model

Guest addresses for geometry, scratch, instance descriptions and three structure blocks are fixed constants. Geometry and scratch translate to host buffers through the driver's address space, structure blocks through the registry, and rewritten instance descriptions are written to an upload buffer. The quad is built with fast trace and compaction allowed; the pair allows updates. Builds share one scratch buffer and the crate records a UAV barrier after each build or copy.

The root signature adds a fifth parameter, a root SRV for the box bounds (24 bytes each: minimum then maximum). The result buffer holds two `uint4` per ray: hit kind (1 triangle, 2 procedural), instance ID, instance index and primitive index; then geometry index, `t` and the two barycentrics as raw bits. The CPU reference transforms each triangle to world space in double precision and intersects the axis-aligned rays in the plane.

## Results

On Windows 11 x64 with Rust 1.98.1 and DXC from Windows SDK 10.0.26100, all eleven cases passed on an NVIDIA GeForce RTX 4060 (driver 32.0.16.2140) and on WARP, both reporting tier 1.1. The quad compacted from 2816 to 1152 bytes on the RTX 4060; WARP reports equal sizes (216 bytes). WARP terminated with an access violation while building a top level with a null instance structure address; the inactive structure replaced null addresses and both adapters pass.

Ray dispatch state objects and indirect dispatch are not covered yet.
