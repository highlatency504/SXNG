# Guest shader linking

`Engine/compat/guest-shader` reads the native programs of a guest shader container and describes, for the [shader translator](SHADER-TRANSLATION.md), how each program receives its root arguments and stage data. It contains no unsafe code and performs no I/O.

| Entry point | Result |
| --- | --- |
| `programs` | The native programs of a container, with their code, wave size, root parameters, resources and stage state. |
| `link` | A `Linkage` with the translator `Environment` of one program and the `RootBinding` list that fills its user data. |
| `program_register` | The root view register that holds the program's own code. |

A caller creates a host shader in five steps:

1. Parse the container with the [shader decoder](SHADER-IR.md) and call `programs`.
2. Call `link` for the program that matches the pipeline stage.
3. Decode `NativeProgram::code` with `NativeProgram::wave`.
4. Translate it with `Linkage::environment` and compile the result with the wave size of the interface.
5. Build the root signature from the interfaces of all stages, as described in [the shader interface](PIPELINE.md#shader-interface).

`link` takes a function that returns the component type of a typed binding, because the container does not state it. Return `Float32` when the type is unknown.

## Native programs

The bytecode part of the container holds an index of blocks. Each native block is compressed and contains one program per hardware stage. A container may hold several blocks, and `programs` returns all of them in order. The unpacked size is limited to 16 MiB.

`NativeProgram::code` is ready for decoding. Pixel color exports are already replaced by their 32-bit form, so the host render target performs the format conversion.

## User data

Each stage receives one block of 32-bit root constants. `RootBinding` states what the caller writes at `first_word`:

| `source` | Content |
| --- | --- |
| `Constants` | `words` values of the guest root constants, from the first one. |
| `Table { offset }` | The byte offset of the guest table in its descriptor heap plus `offset`. Resource descriptors take 32 bytes and samplers 16. |
| `ResourceHeap`, `SamplerHeap` | The byte offset of the heap start, normally zero. |
| `View` | Nothing. Bind the guest address to the given root view of space 1001. |

`parameter` is the index in the guest root signature. Root views use that index as their register, so stages that share a parameter share the view. Words at or beyond `Interface::user_data` are not read and can be omitted.

A program that reads constants stored next to its code adds the read-only root view `program_register(stage)` to its interface. Bind it to a buffer that holds `NativeProgram::code`.

## Stage data

| Stage | Registers |
| --- | --- |
| Compute | Thread identifiers in the first vector registers. Group identifiers follow the user data. Shared memory takes its size from the program. |
| Vertex | Vertex and instance identifiers in vector registers 0 and 3. Vertex attributes in the registers that the program names, supplied by the host input layout. |
| Pixel | Barycentrics, position, front face and coverage in the fixed hardware order of the enabled inputs. Attributes and color exports are matched to signature rows and render targets. |

Color exports are numbered over the targets that the program writes. A signature target without an export is omitted from the host shader.

A register that the hardware fills but this contract does not describe is marked `Unavailable`. Translation fails with `UnresolvedRegister` if the program reads it.

## Errors

`Error` names the container, its block index, a block, the payload or a hardware stage, with a byte offset and the reason. Offsets of the payload are relative to the unpacked data. Container errors of the decoder are wrapped. Malformed input never panics.

## Limits

The following return a typed error:

- Local, hull, export, geometry and mesh programs. `programs` returns them with `StageState::Merged`, and `link` rejects them.
- Static samplers that occupy user data. Samplers that the code builds from constants become static samplers during translation.
- 16-bit interpolants, 16-bit signature elements and scratch memory.
- Clip and cull distances, layer and viewport outputs, and primitive identifiers.
- Resources selected directly from a heap, whose view type the program does not declare.
- Tables that mix samplers with resources, and structured views without a stride.

Hash validation of the container and the choice between several programs of one stage belong to the caller.

## Sources and verification

The native part has no public specification. Its constants come from interoperability research, and the crate includes no third-party source code. Register conventions follow the AMD documents cited by the [shader decoder](SHADER-IR.md#sources-and-verification).

The [lab kit](https://github.com/highlatency504/SXNG/tree/lab/kits/guest-shader) generates synthetic containers, links and translates them, builds the root signature with the pipeline module and compares GPU readback with CPU results. It also mutates containers and checks every documented error.
