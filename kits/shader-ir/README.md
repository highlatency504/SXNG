# Shader IR laboratory

Run from the lab checkout with the matching product checkout and its pinned Rust toolchain installed.

```powershell
python -B kits/shader-ir/check.py <path-to-product-checkout>
```

To also compare the operation tables with the LLVM definitions they come from, download the pinned files once and pass their directory. The download is checked by hash.

```powershell
python -B kits/shader-ir/opcodes.py <definitions>
python -B kits/shader-ir/check.py <path-to-product-checkout> --llvm <definitions>
```

The kit builds the product crate and its tools in a temporary directory with Clippy warnings treated as errors. It uses no GPU and no external shaders.

| Check | Coverage |
| --- | --- |
| Synthetic cases (`check.rs`) | Containers, signatures and every `PSV0` version and stage; operand types, constants, modifiers and implicit state; diamonds, loops and unreachable data; the section and offset of each error; every truncated prefix; 260,000 deterministic mutations. |
| Assembler round trip | Each supported operation is encoded with varied operands, decoded, printed as assembly and assembled again by the LLVM build in the pinned toolchain. The bytes must match for wave32 and wave64. |
| Operation tables | Each name and opcode number in the crate matches the LLVM definitions. Reported as skipped without `--llvm`. |
| Compiled containers | Vertex, pixel and compute shaders from the kit are compiled with `dxc.exe` and compared with their source declarations. The check is reported as skipped when the Windows SDK compiler is missing. |

`encodings.rs` clears fields that an operation does not use before comparing. It also clears three fields the assembler cannot express: device coherence on buffer atomics, residency status on typed buffers and the upper-half destination of `V_INTERP_P2_F16`. Gathers that combine 16-bit data with residency status are excluded, as are instructions reading more than two scalar values. The three fields and that gather have fixed cases in `check.rs`, based on the instruction set guide rather than the assembler.

The round trip confirms opcodes, field positions, register counts and modifiers. It does not confirm whether an integer operand is signed or unsigned, nor the implicit state of every operation; `check.rs` covers representative cases.
