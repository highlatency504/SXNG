# Guest shader laboratory

Run from the lab checkout with the corresponding product checkout, the pinned Rust toolchain and the Windows SDK installed.

```powershell
./kits/guest-shader/check.ps1 -SxngRoot <path-to-product-checkout>
```

The kit checks formatting, treats Clippy warnings as errors, builds the product crates and the pipeline module, and runs every case on the hardware adapter. Pass `-Warp` for the software adapter, `-Case <name>` for one case and `-ToolsPath` to select another directory with `dxcompiler.dll` and `dxil.dll`.

`-Inspect <directory>` runs no case. It links, translates and validates every container file in a local directory and prints how many programs of each stage reached each outcome. Keep such files and reports outside Git.

All containers of the cases are synthetic. The kit assembles the programs with the LLVM assembler of the pinned Rust toolchain, packs them with their root layout and signatures, and passes them through `guest-shader`, `shader-translator`, `shader-compiler` and `sxng_pipeline.dll`. Every shader passes the SDK validator before it executes.

| Case | Evidence |
| --- | --- |
| `compute` | One program reads root constants, a root constant buffer, a structured root view and a table with structured, raw, constant, typed and texture views, samples through a sampler table and writes a root view and a second table range. A second program reads constants stored after its code. Both guest wave sizes match the CPU result word by word. |
| `draw` | A vertex and pixel pair uses an input layout, vertex and instance identifiers, packed and flat interpolants, position, front face, a texture table, root arguments shared by index and patched exports to targets 0 and 2. Every pixel of the three targets is compared, for both guest wave sizes. |
| `contract` | The decoded layout and linkage, each documented error, damaged index, block and compressed data, unavailable registers, and 6,000 truncated or altered payloads that must finish without a panic. |

The case code lives in `src`. It reuses the assembler and validator of the [shader compiler kit](../shader-compiler/), the container fixture of the [decoder kit](../shader-ir/) and the device and ABI helpers of the [pipeline kit](../pipeline/).
