# Shader translation

`Engine/compat/shader-translator` lowers a decoded RDNA 2 program from the [shader decoder](SHADER-IR.md) to the typed representation of the [shader compiler](SHADER-COMPILER.md). It contains no unsafe code, has no external dependencies and performs no I/O.

| Entry point | Result |
| --- | --- |
| `Environment` | Describes the state that the program receives and the resources it may reach. |
| `translate` | Returns a `Shader` and the `Interface` that the root signature must provide. |
| `Environment::cache_fields` | Named values that identify the translator version and the environment. |

Compile the returned `Shader` with `Interface::wave_size` as the required wave size. Compute, vertex and pixel programs are supported for both guest wave sizes.

## Environment

| Field | Contract |
| --- | --- |
| `scalars`, `vectors` | Initial content of each register. `None` marks a register that the program must not depend on; it reads as zero. `Unavailable` marks one whose content is not described; reading it is an error. |
| `regions` | Memory that pointers address: a root view, a table of resource descriptors or a table of sampler descriptors. |
| `program` | The region that contains the program itself, for constants addressed from the program counter. Offsets start at the first instruction. |
| `inputs`, `outputs` | Signature elements, the interpolated attribute or export slot of each one, and the packing of compressed color exports. |
| `shared_bytes` | Size of the group-shared memory. |

A pointer occupies two registers. `PointerLow` holds a byte offset into its region, zero or a user-data word, and `PointerHigh` names the same region. A pointer keeps its region through 32-bit additions with carry, moves and matching branches. Loads from descriptor tables use only the low register, so programs may replace the high one with a constant.

A program may build a buffer descriptor around the address of a root view. The stride that it writes into the high address register, with constant masks or a constant pack, is followed and applies to indexed accesses. The record count and format words are not read.

Descriptor words are never read. A load from a resource or sampler table yields a reference to the heap slot at that byte offset, with 32 bytes per resource and 16 per sampler. `DescriptorRange` declares the view that the slots contain. Sampler words that are compile-time constants become a static sampler instead.

## Interface

| Binding | Content |
| --- | --- |
| Constants at `b0`, space 1000 | User data, up to 64 words. `user_data` is the number of words read. |
| `b`, `t` or `u` register, space 1001 | One root view per entry in `views`. |
| Sampler register, space 1002 | One static sampler per entry in `samplers`, in order. `words` holds the guest descriptor and `comparison` selects a comparison sampler. |
| `resource_heap`, `sampler_heap` | The root signature must allow direct indexing of that heap. |

`wave_size` is set when results depend on the lane layout: a mask read as a number, a lane index or an operation across lanes. Those shaders need a host wave of the guest size. All others run on any wave size.

The layout matches the [shader interface](PIPELINE.md#shader-interface) of the pipeline module, which builds the root signature from these fields.

## Behavior

| Topic | Contract |
| --- | --- |
| Execution mask | Tracked per lane. Writes, memory operations and exports take effect only for active lanes. |
| Scalar registers | Hold one value per wave. Lane masks stay per lane until the program uses them as numbers. |
| Control flow | Keeps the program's blocks and branches. Irreducible flow is reported by `compile`. |
| Memory order | `S_BARRIER` synchronizes the group and its shared memory. `S_WAITCNT_VSCNT` orders device memory. Other wait instructions have no host equivalent and are ignored. |
| Narrow stores | 8- and 16-bit stores update the containing word atomically. |
| Atomics | 32-bit operations without a host equivalent use a compare-exchange loop. |
| Fused multiply-add | 64-bit operations are fused. The device chooses for smaller types. |
| Float to half | Uses the rounding of the device, except for the pack that truncates, which is exact. |
| Denormals and rounding | Denormal mode changes are ignored; choose the mode in the compiler options. A change to any rounding other than nearest even is an error. |

## Errors

`Error` holds the byte offset of the instruction, or none when the environment is at fault, and the reason. `translate` never panics and never omits an operation that it does not implement. `Host` wraps an error of the compiler's builder.

## Cache keys

Add `cache_fields` to the fields of the compiler options. The program bytes and the guest wave size belong to the key input. `VERSION` increases whenever the output for an unchanged input can differ. Translation is deterministic.

## Limits

The following return a typed error:

- 64-bit atomics, append and consume counters, and scratch memory.
- Relative register addressing, hardware registers other than the denormal and rounding modes, traps and messages other than vertex space allocation.
- Lane shuffles that leave a quad.
- Other descriptors that are built at run time or read from ordinary memory, and tables that differ between branches.
- Typed buffer loads with a byte offset, and formats that the view does not declare.
- Comparison samples with a bias, gradients or a level other than zero, and gradient samples of cubes.
- 16-bit normalized conversion and double-precision rounding, square root, exponent and mantissa operations.

## Verification

The [lab kit](https://github.com/highlatency504/SXNG/tree/lab/kits/shader-compiler) assembles synthetic programs with the LLVM assembler in the pinned Rust toolchain, translates them for both guest wave sizes and compares the GPU readback with CPU results. It also runs generated programs with nested control flow and validates generated instructions of each encoding.
