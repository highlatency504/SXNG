# Shader decoding and intermediate representation

`Engine/compat/shader-ir` turns a shader container and its native code into a typed, verified representation for the [shader translator](https://github.com/highlatency504/SXNG/issues/12). The crate has no dependencies and no unsafe code, borrows its input and performs no I/O.

| Entry point | Result |
| --- | --- |
| `Container::parse` | Parts, digest, feature flags and DXIL bytecode range. |
| `Signature::parse` | Elements of the `ISG1`, `OSG1` and `PSG1` parts. |
| `Pipeline::parse` | Stage, stage state, lane limits, resource bindings, interfaces, thread group and entry name from `PSV0`. |
| `Program::decode` | Instructions and control-flow graph of an RDNA 2 program for one wave size. |
| `Module::decode` | The metadata and program joined and checked against each other. |

The caller supplies the native code and its wave size separately from the container. The container part that carries native code has no public specification, so locating it is outside this contract.

## Program

Decoding starts at offset 0 and follows reachable code only. Bytes after a terminator that no branch reaches are treated as data. A decoded program guarantees that:

- Instructions are ordered by offset and never overlap. Each one belongs to exactly one block.
- Blocks are ordered by offset, block 0 is the entry, and every successor has a matching predecessor.
- `Block::instructions` excludes the control instruction, whose index is in `Block::control`. A block without one falls through to the next block.
- Every branch target is an instruction inside the program.

## Instructions

An instruction holds its opcode, byte offset and size, destinations, sources, output modifiers, lane shuffle and encoding-specific attributes.

| Element | Meaning |
| --- | --- |
| `Operand::ty` | Kind, bit width and lane count as the operation interprets it. Lane masks take the width of the wave. |
| `Operand::role` | Separates data from addresses, offsets, descriptors, samplers and residency status. |
| `Operand::constant` | Bit pattern of an inline or literal constant at the operand width. Literals fill the upper half of a 64-bit float and are sign- or zero-extended for integers. Packed operands return no value. |
| `Traits` | Implicit SCC, VCC, EXEC and M0 use, a destination that is also read (`DST_IN`) and the class of memory operation. |
| `Attributes` | Offsets in bytes, coherence bits, image addresses by component, export target and similar fields. |

Implicit state appears only in `Traits`. Vector instructions also depend on EXEC, which is not repeated on each one. `V_CMPX` lists EXEC as its destination. Image addresses name each component with its register, half and type, so consumers do not repeat the packing rules.

Fields that the hardware ignores for an operation, such as an unused register field, are ignored here as well. Modifiers that an operation does not accept are errors.

Vector operations with no encoded operands keep their base width. In VOP1 and VOP3 encodings of `V_NOP`, `V_PIPEFLUSH` and `V_CLREXCP`, unused bits do not select register operands, modifiers or trailing instruction words. A VOP3 instruction still requires both of its base words.

## Errors

Each `Error` names the container, a part or the program, with a byte offset inside that section. Part offsets are relative to the start of the container. Program offsets point to the instruction, or to the branch for an invalid target. Malformed input never panics, and allocation is bounded by the input size.

## Coverage and limits

The tables hold 1108 operations. The following are rejected with a localized error:

- Indirect jumps, calls and subvector loops.
- Global wave sync, ordered count, address probe, `IMAGE_GATHER4H` and `IMAGE_MSAA_LOAD`.
- `S_WAIT_IDLE`, `DS_NOP` and coarse-derivative samples (`IMAGE_SAMPLE_CD` and its variants).
- Buffer and flat transfers to the local data share, and residency status on buffer stores and atomics.
- Lane shuffles or sub-dword selection on 64-bit operands, and lane shuffles on comparisons.

The container digest is exposed without verification. The view-dependency tables at the end of `PSV0` are not read. Limits that depend on several operands, such as the number of scalar values one vector instruction may read, are not checked. Decoding does not establish that a translated shader produces the same results; that belongs to the translator.

## Sources and verification

The container layout follows [`DxilContainer.h`](https://github.com/microsoft/DirectXShaderCompiler/blob/397ffb2264b4650c97b2418ec9a0f07228719317/include/dxc/DxilContainer/DxilContainer.h) and [`DxilPipelineStateValidation.h`](https://github.com/microsoft/DirectXShaderCompiler/blob/397ffb2264b4650c97b2418ec9a0f07228719317/include/dxc/DxilContainer/DxilPipelineStateValidation.h). No source code from them is included. Operation names and opcode numbers come from the LLVM instruction definitions; [the provenance record](../Engine/compat/shader-ir/PROVENANCE.md) lists the revision, files and license. The AMD [RDNA 2 instruction set guide](https://docs.amd.com/v/u/en-US/rdna2-shader-instruction-set-architecture) of November 2020 is the reference for instruction behavior. No text from it is reproduced.

Encodings are checked against the LLVM assembler in the pinned Rust toolchain. It settled two points where the guide is ambiguous or differs: the opcode position in data-share instructions, and the row-share and row-exchange shuffles. Where the assembler cannot express a combination, the decoder follows the guide: residency status on typed buffers and on 16-bit gathers, device coherence on buffer atomics, and the upper-half destination of `V_INTERP_P2_F16`.

The [lab kit](https://github.com/highlatency504/SXNG/tree/lab/kits/shader-ir) reproduces these checks with synthetic data.
