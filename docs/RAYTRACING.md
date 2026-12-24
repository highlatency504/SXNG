# Ray tracing

`sxng-raytracing` (`Engine/compat/raytracing`) adapts guest acceleration structures to Windows D3D12 ray tracing. It validates build descriptions, translates guest GPU addresses, places structures in host buffers, rewrites instance descriptions and keeps structure memory alive while GPU work can read it. Guest entry points call it after reading their own ABI structures; the [ray tracing kit](https://github.com/highlatency504/SXNG/tree/lab/kits/raytracing) verifies it with synthetic scenes.

## Capabilities

`host::support` reads `D3D12_FEATURE_D3D12_OPTIONS5`. Tier 1.0 provides acceleration structures and ray dispatch. Tier 1.1 adds inline ray queries, indirect ray dispatch and the extended vertex formats. A missing feature returns `Error::Unsupported`, which maps to `E_NOTIMPL`.

Without acceleration structure support, `host::prebuild` reports zero result and scratch sizes. A guest that receives zero sizes allocates and builds nothing. Builds, updates and copies are refused with `Unsupported`.

## Build descriptions

A `Build` holds build flags and either bottom-level geometries or a top-level instance count and address. Geometries are triangles or boxes with geometry flags. `host::read_inputs` reads a `D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS` in the Windows x64 layout, including array and pointer-array geometry layouts. Vertex and box strides use the low 32 bits of their field, as in Windows D3D12. A stride may be zero or smaller than the element.

| Rule | Result |
| --- | --- |
| Build flags other than allow update, allow compaction, fast trace, fast build, minimize memory and perform update | `Unsupported` |
| Fast trace together with fast build | `Invalid` |
| Geometry flags other than opaque and no duplicate any-hit | `Unsupported` |
| A bottom level mixing triangles and boxes | `Invalid` |
| Vertex formats: R32G32, R32G32B32, R16G16 and R16G16B16A16 float, R16G16 and R16G16B16A16 snorm; with tier 1.1 also R16G16B16A16 and R16G16 unorm, R10G10B10A2 unorm, R8G8B8A8 and R8G8 unorm and snorm | Other formats are `Invalid`; tier 1.1 formats on tier 1.0 are `Unsupported` |
| Index formats: none, R16_UINT, R32_UINT | Others are `Invalid` |
| Non-indexed vertex counts and index counts are multiples of 3; index data requires an index format; indexed geometry requires vertices | `Invalid` |
| Vertex address and stride aligned to the component size, index address to the index size, transform to 16 bytes, boxes and box stride to 8 bytes, instance descriptions to 16 bytes | `Misaligned` |
| At most 2²⁴ instances, 2²⁴ geometries and 2²⁹ primitives | `Limit` |

`Build::resolve` translates every guest address through an `AddressSpace` with the exact extent the build reads: 48 bytes of transform, `count × size` bytes of indices, `(count − 1) × stride + element` bytes of vertices, where formats with an ignored fourth component read 6 or 3 bytes per vertex and `(count − 1) × stride + 24` bytes of boxes. An untranslated range returns `Unmapped` with its field. Top-level builds are resolved through instance rewriting.

## Structure memory

Structure memory consists of blocks: guest address ranges backed by host buffers in the acceleration structure state, both 256-byte aligned and not overlapping. `host::structure_buffer` creates such a buffer. A structure is placed at a 256-byte aligned guest address inside a block, with at least the host prebuild result size before the block ends; otherwise placement returns `Misaligned`, `Unmapped` or `TooSmall`. Guests size their structures with the host prebuild sizes.

A size query happens before the guest has placed its data, so `host::prebuild` applies only the rules that do not depend on addresses. It gives the host a fixed nonzero address for every buffer the build will read. A transform is present when its address is not zero.

`Registry::record` places a build and returns the host destination. A new structure replaces every structure whose range it overlaps. An update needs a source structure of the same level that was built with allow update and has the same flags apart from allow update and perform update; otherwise it returns `NoStructure` or `Invalid`. An update without allow update is the last one. An updated structure keeps the size of its source, which can be a compacted size, and replaces its source in place or lies outside it. Any other overlap returns `Overlap`, also for copies and compactions. `Registry::copy` places a clone of a structure, keeping its level, flags and held blocks. `Registry::compact` does the same for a compaction and requires a structure built with allow compaction and a nonzero compacted size; `Registry::compactable` returns the host address to query.

## Instances

An instance description is 64 bytes: a row-major 3×4 transform, then a word with the instance ID in bits 0–23 and the mask in bits 24–31, a word with the hit group contribution in bits 0–23 and the flags in bits 24–31, and the structure address. `Registry::rewrite` replaces each guest bottom-level address with the host address of the recorded structure and collects the blocks those structures lie in. An address that names no bottom-level structure is replaced by an inactive structure and its mask is set to 0, so it can never be hit; the rewrite counts these instances. A zero address is kept.

`host::inactive_structure` records the build of the inactive structure: one degenerate triangle in buffers owned by the returned value, which the device keeps for its lifetime. The inactive structure avoids null structure addresses, which a host implementation tested here did not accept.

The rewritten descriptions are written to host memory and the top-level build reads them there (`Build::with_instances`). For descriptions in GPU memory, `Registry::bottom_table` returns every bottom-level structure as a guest-to-host address pair sorted by guest address, with the blocks they lie in, and `rewrite::Rewriter` records a compute pass that copies the descriptions to a host buffer and replaces each structure address by binary search, with the same rule for unknown addresses. The pass is compiled at run time with the in-box FXC compiler for `cs_5_1`; its table entries are four 32-bit words (guest low, guest high, host low, host high) and descriptions are read and written 16-byte aligned. A top level built this way holds every block of the table.

## Lifetime

Blocks are reference counted. A top-level structure holds the blocks of the bottom levels its instances name. `Registry::holds_of` returns a structure's block and its holds; the caller passes them to `Registry::retain` with the fence value of the submission that reads them, and `Registry::complete` drops every retention at or below the completed value. `Registry::release` ends the guest's block and every structure in it. Its host buffer is released when the last holder drops: the registry, a top level that names it, or an unfinished submission.

The registry is not synchronized internally. Its owner, the graphics device adapter, serializes access. Host recording functions write to the caller's command list and record a global UAV barrier after each build and copy, so later builds, copies and traces in the same list observe the result.

## Host operations

| Function | Contract |
| --- | --- |
| `support` | Host tier from the device. |
| `prebuild` | Host result, scratch and update scratch sizes for a valid build; zero sizes without support. |
| `record_build` | Validates the build and records it with 256-byte aligned destination and scratch. An update requires a source address and a build rejects one. |
| `record_copy` | Records a clone or compaction between 256-byte aligned structures. |
| `record_compacted_sizes` | Records the compacted size of each 256-byte aligned source structure as a u64 at an 8-byte aligned destination, followed by a UAV barrier. |
| `structure_buffer` | Default-heap buffer with unordered access in the acceleration structure state. |
| `inactive_structure` | Inactive structure for unknown instance references. |
| `rewrite::Rewriter::record` | Records the GPU instance rewrite followed by a UAV barrier; the destination must then move to a state the top-level build can read. |
| `read_inputs` | Unsafe: the inputs and every geometry description they name must be readable during the call. |

## Verification and limitations

The kit covers Windows header constants and input layouts, validation and registry errors, capability results, a synthetic two-level scene traced with inline ray queries against a CPU reference, unknown and masked instances, compaction through the emitted size, clone copies and in-place updates, procedural boxes, and release during in-flight work.

The [guest builder bridge](D3D12X-DEVICE.md#guest-acceleration-structures) covers the exported constructor, size queries, native geometry batches, clone copies and rehydration from the supplied descriptions. Console-specific geometry encodings, compact copies, ray dispatch state objects and indirect ray dispatch need their own cases.
