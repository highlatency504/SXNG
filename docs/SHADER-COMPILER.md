# Shader compiler

`Engine/compat/shader-compiler` compiles a typed host representation into signed DXIL containers that Direct3D 12 accepts directly. It targets shader model 6.6, contains no unsafe code, has no dependencies and performs no I/O. The output needs no redistributable compiler or validator.

| Entry point | Result |
| --- | --- |
| `Builder` | Constructs a `Shader` and reports a type error at the operation that causes it. |
| `compile` | Verifies the complete `Shader` and returns the container bytes. |
| `Options::cache_fields` | Named values that identify the compiler version, target and translation options. |

## Representation

A `Shader` has a stage, input and output elements, resources, group-shared words, values and blocks. Compute, vertex and pixel stages are supported. Values are in static single-assignment form and have one scalar type: `Bool`, `I16`, `I32`, `I64`, `F16`, `F32` or `F64`. Operations with several results return one value per component.

`compile` accepts any `Shader`, including one modified after the builder finished, and guarantees that:

- Block 0 is the entry and has no predecessor. Every reachable block has a terminator, and control flow is reducible.
- Every use is dominated by its definition. Each phi lists exactly the reachable predecessors of its block.
- Operand types, address components and resource kinds match the operation, and the operation is available in the stage.
- Constant descriptor indices are inside their range, binding ranges of one class do not overlap, and signature registers do not overlap.

Unreachable blocks are ignored. Operations without effects are removed when no live value uses them.

## Behavior

| Topic | Contract |
| --- | --- |
| Shift amount | Uses the low bits that address the operand width. |
| Division | An integer divisor of zero has no defined result. |
| Float to integer | A value outside the destination range has no defined result. |
| Bit searches | Count from the named end and return `0xffffffff` when no bit qualifies. |
| Multiply-add | 64-bit operands are fused. The device chooses for smaller types. |
| Fast math | Never enabled, so NaN, infinity and signed zero reach the driver unchanged. |
| Denormals | `Any` leaves the choice to the device. `Preserve` and `Flush` apply to 32-bit operations. |
| Barriers | A global resource barrier includes the group scope. Synchronization without a memory scope also orders group-shared memory. |
| Descriptors | `Binding::Range` indexes from the start of the range and `Binding::Heap` from the start of the bound heap, which the root signature must allow. Mark the index `non_uniform` when lanes may disagree. |
| Buffer addresses | Raw buffers take a byte offset, structured buffers an element and a byte offset, and typed buffers an element. Byte offsets are aligned to the component size, up to four bytes. |
| Shared memory | Addresses count 32-bit words. An address outside the declared size has no defined result; a constant one is an error. |
| Constants | A constant-buffer load returns every component of one 16-byte row. |
| Wave size | Accepted for compute only and required from the device when set. |

16-bit types, 64-bit integers, doubles and typed loads other than one 32-bit component depend on device features. The container declares the features that the shader uses.

## Errors

`Error` names the shader, input, output, resource, block or instruction, and the reason. Type errors include the expected and found types. An invalid `Shader` never panics and never produces a container.

## Cache keys

A cached container is valid for one input shader and one set of `cache_fields`. Pass each field as an option of a cache key in the `Options::CACHE_DOMAIN` domain, with the input shader as the key input. `VERSION` increases whenever the output for an unchanged input can differ. Compilation is deterministic.

## Limits

- Geometry, hull, domain, mesh, amplification and ray-tracing stages are not available.
- Signature elements occupy one register each. Dynamic signature indexing is not available.
- Dual-source blending, view instancing and sampler feedback are not available.
- The input-to-output dependency table is conservative: each output depends on every input.

## Sources and verification

The format follows the public [DXIL specification](https://github.com/microsoft/DirectXShaderCompiler/blob/397ffb2264b4650c97b2418ec9a0f07228719317/docs/DXIL.rst), the [validator hashing specification](https://github.com/microsoft/hlsl-specs/blob/47563f7f8e5a589261dbfeb687fe3d87c32a6691/proposals/infra/INF-0004-validator-hashing.md) and the [LLVM 3.7 bitcode format](https://releases.llvm.org/3.7.0/docs/BitCodeFormat.html). Container details were checked against the output of the Windows SDK compiler. No source code from these projects is included.

The [lab kit](https://github.com/highlatency504/SXNG/tree/lab/kits/shader-compiler) validates each synthetic shader with the Windows SDK validator, executes compute and graphics cases and compares the readback with CPU results.
