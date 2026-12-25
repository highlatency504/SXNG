# Shader compiler laboratory

Run from the lab checkout with the corresponding product checkout, the pinned Rust toolchain and the Windows SDK installed.

```powershell
./kits/shader-compiler/check.ps1 -SxngRoot <path-to-product-checkout>
```

The kit checks formatting, treats Clippy warnings as errors, builds the product compiler, decoder and translator with synthetic shaders and runs every case on the hardware adapter. Pass `-Warp` for the software adapter, `-ValidateOnly` to skip execution, `-Case <name>` for one group and `-ToolsPath` to select another directory with `dxcompiler.dll` and `dxil.dll`. All shaders pass the SDK validator before they execute.

| Case | Evidence |
| --- | --- |
| `integer`, `float` | One readback column per operation, compared with a CPU result over edge-value combinations. 16-bit, 64-bit and denormal modes run when the adapter supports them. |
| `memory` | Raw, structured, typed and constant buffers, thread identifiers, shared memory, atomics and compare-exchange loops. |
| `control` | Loops, nested exits, simultaneous phi assignment and unreachable blocks. |
| `control-flow` | Divergent and uniform branches, multi-exit loops, deep nesting, long block chains and rejected control flow. |
| `texture` | Loads, sampling modes, gathers, comparisons, descriptor indexing, direct heap access, storage textures and size queries. |
| `wave` | Reductions, scans, ballots, lane and quad exchange, compared per observed wave, and required wave sizes. |
| `graphics` | Vertex and pixel pairs with interpolation, derivatives, discard, depth output, two targets, sampling and pixel-shader buffer writes. |
| `coverage` | Validator-only signatures and resource shapes for each supported stage. |
| `contract` | Typed errors with locations, structural mutations, validator rejection of altered containers, determinism and cache fields. |
| `translate-vector`, `translate-scalar` | Guest arithmetic, conversions, comparisons, packed and sub-word operands over edge values, for both guest wave sizes. |
| `translate-flow` | Execution masks, divergent loops, nested exits, mask arithmetic and uniform branches. |
| `translate-wave` | Lane counts, mask words, lane reads and writes. Executes only when the host wave matches the guest wave. |
| `translate-memory`, `translate-image` | Pointers, descriptor tables, every buffer view, shared memory, atomics, sampling, gathers and storage textures. |
| `translate-graphics` | Vertex and pixel pairs with interpolation, quad shuffles, discard, depth, compressed exports and resources. |
| `translate-random` | Generated structured programs compared with a CPU model, and random instructions of every encoding checked by the validator. |
| `translate-contract` | Typed errors with offsets, environment checks, reported interface, cache fields and determinism. |

The translation cases assemble their programs with the LLVM assembler of the pinned Rust toolchain.

The integer-to-double conversion case executes only on hardware because the software adapter returns a wrong sign for the equivalent reference compiler output. The validator still checks that shader on every adapter.
