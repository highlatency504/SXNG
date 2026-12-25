# Pipeline and signature contracts

`sxng_pipeline.dll`, built from `Engine/compat/pipeline`, turns guest pipeline descriptions into host D3D12 pipeline state objects. It reads guest pipeline state streams, combines their state with host shader bytecode and a serialized root signature, identifies every pipeline by content, adapter and driver, keeps a verified cache of compiled pipelines and checks root bindings against descriptor heaps. The D3D12.X adapter routes guest pipeline creation through this module in the graphics integration task.

## Design decision

**Context.** Guest pipeline creation supplies a state stream, guest shaders and a root signature. Shader translation produces host bytecode and the root signature that its bindings require. Pipeline creation is expensive and its results depend on the adapter and driver.

**Options.** Pipelines could be built inside the D3D12.X adapter or in a separate module with a C ABI that takes already translated shaders.

**Decision.** A separate module receives host bytecode and a serialized host root signature together with the guest state stream. It owns stream parsing, state defaults, identity, caching and binding checks, independently of shader translation and of the guest object model.

**Consequences.** The adapter resolves guest shader and root signature objects before calling the module, and stores the returned pipeline with its guest object. Translation changes alter the identity through the host bytecode and root signature.

**Validation.** The [pipeline kit](https://github.com/highlatency504/SXNG/tree/lab/kits/pipeline) executes compute and draw pipelines through the module and verifies identities, cache entries, errors and binding checks.

## Exports

All functions use the `system` calling convention, return an HRESULT and never unwind. Required outputs are initialized before validation; a null or misaligned required output returns `E_POINTER`. Optional `Diagnostic` outputs receive the failure.

| Export | Contract |
| --- | --- |
| `SxngPipelineFactoryCreate(device, desc?, out factory, out diagnostic?)` | Creates a factory for an `ID3D12Device2`-capable device. A null descriptor disables the cache. |
| `SxngPipelineFactoryAdapter(factory, out identity)` | Returns the adapter identity used by the factory. |
| `SxngPipelineFactoryDestroy(factory)` | Destroys the factory. Pipelines remain valid. |
| `SxngPipelineIdentifyGraphics(factory, request, out result, out diagnostic?)` | Validates a graphics request and returns its identity without creating it. |
| `SxngPipelineCreateGraphics(factory, request, out pipeline, out result?, out diagnostic?)` | Creates a vertex or mesh graphics pipeline. |
| `SxngPipelineCreateCompute(factory, request, out pipeline, out result?, out diagnostic?)` | Creates a compute pipeline. |
| `SxngPipelineState(pipeline, out state)` | Returns `ID3D12PipelineState` with a new reference. |
| `SxngPipelineRootSignature(pipeline, out root)` | Returns `ID3D12RootSignature` with a new reference. |
| `SxngPipelineCheckBindings(pipeline, bindings, count, resources, samplers, out diagnostic?)` | Checks root bindings against heap sizes. |
| `SxngPipelineDestroy(pipeline)` | Destroys the pipeline object and releases its references. |
| `SxngPipelineBuildRootSignature(interface, buffer?, capacity, out size, out diagnostic?)` | Serializes the host root signature for a translated shader interface. |

## Structures

All structures use C layout, natural alignment and little-endian fields. Versions are 1 and flags are 0, except `GraphicsRequest.flags`, where bit 1 selects console subobject numbering; other values return `E_INVALIDARG` with phase `Config`.

| Structure | Size | Fields |
| --- | ---: | --- |
| `FactoryDesc` | 16 | `u32 version`, `u32 flags`, `const u16* cache_directory` |
| `Blob` | 16 | `const u8* data`, `usize size`; null and zero mean absent |
| `GraphicsRequest` | 152 | `u32 version`, `u32 flags`, then `Blob` root_signature, vs, ps, ds, hs, gs, amplification, mesh, stream |
| `ComputeRequest` | 40 | `u32 version`, `u32 flags`, `Blob root_signature`, `Blob cs` |
| `CreateResult` | 72 | `u8 identity[32]`, `u8 content[32]`, `u32 cache`, `u32 kind` (1 graphics, 2 compute) |
| `AdapterIdentity` | 32 | `u32 vendor`, `u32 device`, `u32 subsystem`, `u32 revision`, `u64 driver`, `u64 luid` |
| `Binding` | 24 | `u32 parameter`, `u32 kind`, `u32 first`, `u32 reserved`, `u64 address` |
| `Diagnostic` | 24 | `u32 phase`, `i32 hresult`, `u32 subobject`, `u32 offset`, `u32 parameter`, `u32 range` |
| `InterfaceDesc` | 32 | `u32 version`, `u32 flags`, `u32 stage_count`, `u32 view_count`, `const StageInterface* stages`, `const RootView* views` |
| `StageInterface` | 24 | `u32 stage`, `u32 user_data`, `u32 sampler_count`, `u32 reserved`, `const D3D12_STATIC_SAMPLER_DESC* samplers` |
| `RootView` | 8 | `u32 kind`, `u32 register` |

The cache directory is a NUL-terminated UTF-16 path of up to 1,024 units, created when missing. Shader and root signature blobs hold up to 64 MiB. Diagnostic fields that do not apply hold `0xFFFFFFFF`.

## State streams

The stream uses the D3D12 pipeline state stream layout: an 8-byte aligned buffer of at most 1 MiB in which each subobject starts at an 8-byte boundary with a `u32` type. Its payload follows at offset 4, or at offset 8 when the payload contains pointers. The next subobject starts at the end of the payload rounded up to 8 bytes; the last one may end at the stream end.

| Types | Handling |
| --- | --- |
| 8 blend, 9 sample mask, 10 rasterizer, 11 depth-stencil, 12 input layout, 13 strip cut, 14 topology, 15 render target formats, 16 depth format, 17 sample description, 21 depth-stencil 1 | Read into the pipeline state. |
| 0 root signature, 1–6 shaders, 19 cached pipeline, 24 amplification, 25 mesh | Skipped; the request and the cache supply them. |
| 18 node mask 0 or 1, 20 flags 0, 7 stream output without entries, 22 view instancing without views | Accepted. Other values return `E_NOTIMPL`. |
| 26–28 | `E_NOTIMPL`. |
| 23 and other values | `E_INVALIDARG`. |

With console numbering, types 23 and 24 are amplification and mesh shaders and are skipped like their desktop counterparts 24 and 25, types from 25 return `E_NOTIMPL` with the type as given, and type numbers below 23 keep their desktop meaning. Equivalent streams in either numbering share an identity.

A repeated type returns `E_INVALIDARG`; depth-stencil and depth-stencil 1 count as the same subobject. A truncated subobject returns `E_INVALIDARG` with its type and offset. Input layouts are copied during the call: at most 32 elements, input slots below 32 and semantic names of 1 to 255 bytes.

Missing subobjects take the D3D12 defaults: opaque writes to all channels without blending or logic operations, a sample mask of all bits, solid fill with back-face culling, clockwise front faces and depth clipping, depth testing with `LESS` and writes enabled, stencil disabled with masks 0xFF, no input elements, strip cut disabled, an undefined topology, no render targets, an unknown depth format and one sample.

After parsing, at most eight render targets may be declared, unused formats must be unknown, the sample count must be a power of two up to 32, the strip cut value 0 to 2 and the topology type 0 to 4. Violations return `E_INVALIDARG` with phase `State` and the subobject type.

## Shaders and creation

Every stage holds a DXBC container of at least 32 bytes. A graphics request has either a vertex shader or a mesh shader; hull and domain shaders appear together; mesh pipelines have no hull, domain or geometry shader; amplification requires mesh; vertex pipelines declare a topology and mesh pipelines declare no input elements. Violations return `E_INVALIDARG` with phase `Shader` or `State` and the stage's subobject type.

The serialized root signature, version 1.0 or 1.1, or 1.2 when it converts to 1.1, is deserialized and created on the device. The host stream contains the root signature, the present stages and the complete effective state: blend, sample mask, rasterizer, depth-stencil 1, input layout and strip cut for vertex pipelines, topology, render target formats, depth format and sample description. D3D12 validates linkage between stages, the input layout and the root signature; its errors return with phase `Create`.

## Identity

The content digest is SHA-256 of `SXNGPSO-CONTENT\0`, `u32 1`, `u32 kind` and a sequence of parts, each `u32 tag`, `u64 length` and bytes: the root signature (tag 0), each stage in the order vertex, hull, domain, geometry, amplification, mesh, pixel (tag equal to its subobject type) or the compute stage (tag 6), and for graphics the effective state (tag 100). The state part encodes every field listed above as little-endian `u32` values, floats by their bit pattern, and input elements with their semantic names.

The identity is SHA-256 of 68 bytes: `SXNGPSO\0`, `u32 1`, the adapter vendor, device, subsystem and revision as `u32`, the user-mode driver version from `IDXGIAdapter::CheckInterfaceSupport(IDXGIDevice)` as `u64`, and the content digest. The adapter LUID is reported but excluded, so identities survive restarts. Equivalent streams that spell out or omit default subobjects share an identity.

## Cache

With a cache directory, each pipeline has the entry `<identity in lowercase hex>.pso`: an 88-byte header with `SXNGPSOC`, `u32 1`, `u32 0`, the identity, the blob length as `u64` and the SHA-256 of the blob, followed by the blob from `ID3D12PipelineState::GetCachedBlob`. Entries are written to a temporary file and renamed into place.

| `cache` | Meaning |
| ---: | --- |
| 0 | No cache directory. |
| 1 | A valid entry was accepted by D3D12. |
| 2 | No entry existed; the compiled pipeline was stored. |
| 3 | D3D12 refused the entry with `D3D12_ERROR_ADAPTER_NOT_FOUND`, `D3D12_ERROR_DRIVER_VERSION_MISMATCH` or `E_INVALIDARG`; the pipeline was compiled again and the entry rewritten. |
| 4 | The entry was unreadable, short, of another format or identity, or failed its hash; it was rewritten. |
| 5 | The pipeline was created, but its entry could not be written. |

## Shader interface

Translated shaders and the D3D12.X adapter share one root signature layout, built by `SxngPipelineBuildRootSignature` from the interface that shader translation reports for each pipeline. Shaders read stage data from register `b0` in space 1000, root views from space 1001 and static samplers from space 1002.

| Parameter | Contents |
| --- | --- |
| 0 to stage count − 1 | One block of root constants per stage, in the order of `stages`, at `b0` space 1000 with the stage's visibility. It holds `max(user_data, 1)` 32-bit values; `user_data` is at most 64. |
| Following parameters | One parameter per distinct root view, sorted by kind and then register, visible to all stages, in space 1001. |

| View kind | Root parameter | DWORD cost |
| ---: | --- | ---: |
| 1 | Root CBV at `b<register>` | 2 |
| 2 | Root SRV at `t<register>` | 2 |
| 3 | Root UAV at `u<register>` | 2 |
| 4 | Table with one SRV at `t<register>` | 1 |
| 5 | Table with one UAV at `u<register>` | 1 |

Root descriptors and table ranges use volatile data and descriptors, the D3D12 root signature 1.0 semantics. Each stage's samplers become static samplers `s0` to `s<n−1>` in space 1002 with the stage's visibility; the module assigns their register, space and visibility and keeps the remaining fields. Stage values are the subobject types 1 to 6, 24 and 25; compute (6) stands alone. Interface flag 1 indexes the CBV/SRV/UAV heap directly, flag 2 the sampler heap, and flag 4 allows an input layout.

The total cost must stay within the 64-DWORD root signature limit; a larger interface returns `E_INVALIDARG` with phase `RootSignature` and the parameter that exceeded it. Unknown or repeated stages, compute mixed with other stages, more than 64 user-data values or 256 samplers per stage, unknown view kinds and nonzero reserved fields return `E_INVALIDARG` with phase `Config` and the parameter. The output is a version 1.1 serialization. When `buffer` is null or `capacity` is smaller than the result, the call writes the required `size` and returns `HRESULT_FROM_WIN32(ERROR_INSUFFICIENT_BUFFER)` without a diagnostic.

## Bindings

`SxngPipelineCheckBindings` takes one binding per root parameter, up to 64, and the descriptor counts of the bound CBV/SRV/UAV and sampler heaps.

| Kind | Parameter | Rule |
| ---: | --- | --- |
| 1 table | Descriptor table | `first` is the table's first descriptor index. Each range starts at `first` plus its offset, with appended offsets following the previous range, and must end within the matching heap. An unbounded range needs its first descriptor inside the heap. |
| 2 constants | Root constants | `first` equals the declared number of 32-bit values. |
| 3 view | Root CBV, SRV or UAV | `address` is nonzero, 256-byte aligned for CBVs and 4-byte aligned otherwise. |

A range outside its heap returns `E_BOUNDS` with the parameter and range. An unknown, repeated, missing or mismatched parameter, a wrong constant count, an invalid address or a nonzero reserved field returns `E_INVALIDARG` with the parameter.

## Diagnostics

| Phase | Value | Source |
| --- | ---: | --- |
| `Config` | 1 | Descriptors, requests, versions, blob sizes and interfaces |
| `Stream` | 2 | Stream layout, unknown, repeated or unsupported subobjects |
| `State` | 3 | Render targets, samples, strip cut, topology and input layout |
| `RootSignature` | 4 | Missing, unreadable or rejected root signatures |
| `Shader` | 5 | Shader containers and stage combinations |
| `Create` | 6 | D3D12 pipeline creation |
| `Cache` | 7 | Cache directory creation |
| `Binding` | 8 | Root binding checks |
| `Device` | 9 | Device removal and adapter queries |

## Ownership and threading

- Request memory, including stream pointers and semantic names, is read only during the call. Created pipelines own copies of everything they keep.
- Factories and pipelines may be used from several threads. Destruction must not run concurrently with other calls on the same object.
- Returned COM interfaces carry their own reference. Pipelines keep their state object and root signature until destruction, independently of the factory.

## Validation and limitations

The pipeline kit verifies compute results and drawn pixels with root constants, descriptor tables, root views, a static sampler, vertex input and blend state; identities and their adapter and driver prefix; cache storage, loading, damage and rejection; error phases; and binding bounds.

Mesh and amplification pipelines are verified with shaders compiled by DXC; D3D12 accepts an undefined topology for them. Stream output, view instancing, depth-stencil 2 and the newer rasterizer subobjects are not supported. Asynchronous compilation, ahead-of-time creation lists and the translator's choice of root views belong to the shader translation and integration tasks; read the [roadmap](ROADMAP.md).
