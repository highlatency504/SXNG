# SXNG pipeline laboratory

This kit loads `sxng_pipeline.dll` and drives its exported ABI with a synthetic D3D12 device, root signatures, HLSL compiled with FXC and pipeline state streams built in the D3D12 layout. The contract is described in the product [pipeline document](https://github.com/highlatency504/SXNG/blob/main/docs/PIPELINE.md).

## Reproduction

From the laboratory root, on Windows x64 with rustup, the MSVC linker, the system D3D12 runtime and `D3DCompiler_47.dll`, build the product engine and pass its Release directory. Mesh cases use `dxc.exe` with `dxil.dll` from the newest Windows SDK under `Program Files (x86)/Windows Kits/10/bin`, or the path in `SXNG_DXC`:

```powershell
./kits/pipeline/check.ps1 -PipelineBin $release -Warp
./kits/pipeline/check.ps1 -PipelineBin $release
```

`-Warp` selects the WARP adapter. Without it, the kit selects the high-performance hardware adapter and rejects software adapters. The recipe pins Rust 1.98.1, checks formatting, runs Clippy with `-D warnings`, makes a locked Release build and runs the probe for up to 120 seconds in a dedicated `runs/` directory, which holds the cache directories and is removed afterward. A failed case returns a nonzero exit code and names the case, result and diagnostic.

## Cases

| Case | Workload and acceptance criterion |
| --- | --- |
| K01 | A compute pipeline with two root constants, a descriptor table holding an SRV, a UAV and an unbounded SRV range, and a root CBV. The binding check passes, and 4,096 elements equal `input × 3 + 7` modulo 2³², with input `i × 2654435761`. |
| K02 | Graphics pipelines draw a textured quad from a vertex buffer into a 64×64 R8G8B8A8 target. Each 16×16 block equals its texel multiplied by the tint constant. The default blend writes the shader color, an additive blend keeps the clear value in blue, and a stream that omits blend, rasterizer and depth subobjects draws the same pixels as the explicit state. |
| K03 | The adapter identity matches DXGI. Two factories agree on the identity. The identity equals SHA-256 of the documented prefix with vendor, device, subsystem, revision, driver version and content digest. Explicit default subobjects and omitted subobjects agree. Each change of vertex or pixel code, root signature, blend, rasterizer, depth, sample mask, target format, input layout or topology, and the compute kind, yields a distinct identity. |
| K04 | A cached compute pipeline is stored, then loaded. A flipped byte and a truncated entry report `Damaged` and are rewritten. A well-formed entry with a blob that D3D12 refuses reports `Rejected` and is rewritten. No temporary files remain. |
| K05 | An unknown subobject, duplicates, a truncated stream, stream output, nine render targets, an undefined topology, invalid stage combinations, a foreign shader container, a missing or corrupt root signature, an input layout that does not match the vertex shader and a root signature without the compute shader's UAV each return the documented HRESULT, phase and subobject. The factory remains usable. |
| K06 | Binding checks reject an unbounded range starting at the heap end and a view past it with `E_BOUNDS` and the range index, and reject wrong constant counts, a misaligned root CBV, missing, duplicate and mismatched parameters, and an unknown parameter with `E_INVALIDARG`. |
| K07 | A vertex and pixel interface with four user-data values each, a pixel static sampler, a root CBV and an SRV table produces the documented parameter order, registers, spaces, visibilities and flags; a short buffer reports the required size. Shaders that read those registers draw the expected pixels through the built root signature. A compute interface with directly indexed heaps sets both heap flags. Repeated, mixed and unknown stages, excess user data, unknown view kinds and an interface over the DWORD budget return the documented phase and parameter. |
| K08 | When DXC and mesh shaders are available, a mesh pipeline and an amplification pipeline built from the shader interface contract fill the target with the colour from the mesh stage's user data and, for amplification, the payload. Their identities differ, their root parameters carry amplification, mesh and pixel visibility, a stream without a topology is accepted for mesh pipelines, and a console-numbered stream carrying the mesh stage as type 24 draws the same pixels with the same identity. A mesh pipeline with an input layout and an amplification stage without a mesh stage are rejected. The case reports `skip` with its reason when either prerequisite is missing. |
| K09 | Without a device dependency: console and desktop numbering of the same mesh stream share an identity; type 23 is rejected with desktop numbering, type 25 returns `E_NOTIMPL` with console numbering, a repeated console mesh subobject and an unknown request flag are rejected. |

`COST` reports the median duration of 20 graphics pipeline creations without a cache and 20 creations that load the cached blob. Compare builds only on the same adapter and driver after measuring A/A variation in separate processes.

## Limitations

Driver rejection is produced with a synthetic blob; a real driver update requires a separate run.
