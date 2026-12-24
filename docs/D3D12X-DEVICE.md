# D3D12.X device and graphics contracts

The adapter exposes guest ABI version 2.4 and translates guest graphics objects to Windows D3D12. Host creation uses the first hardware adapter in the DXGI high-performance order with feature level 12_0 or higher. Each guest object owns its host reference independently and preserves COM identity.

## Device and capability queries

`device::create` validates the version and interface ID, including `ID3D12Device11` (5405c344-d457-444e-b4dd-2366e45aee39). A nonnull output is initialized to null before validation. A successful availability query without an output returns S_FALSE.

The device contains a 0x58-byte guest header, with vtable at offset 0, reference count at 0x0c and dispatch marker at 0x18. It exposes 160 vtable entries. Feature queries validate descriptor sizes and translate shared capabilities, formats and multisampling to the host. A pending ABI slot raises diagnostic exception 0xE0535801 with the method index and object kind (device, queue, fence, allocator, command list).

`GetCustomHeapProperties` (slot 26) writes five 32-bit fields to a 4-byte aligned output. Node masks 0 and 1 map to the single device node. DEFAULT, UPLOAD and READBACK use host properties. Invalid node or heap selections report CUSTOM with unknown CPU property and pool.

## Queues, fences and command recording

`CreateCommandQueue` accepts a 16-byte descriptor for DIRECT, COMPUTE or COPY queues. `CreateCommandQueueX` reads four u32 fields for type, flags, engine and queue index. It shares the creation path, translates to a normal-priority queue on node 1 and delegates physical engine selection to Windows. Queue objects expose 38 entries.

`CreateFence` accepts a u64 initial value, supported flags and an interface ID. The 24-entry fence supports completion value, event registration and signaling. Queue signal and wait use guest slots 16 and 17, validating fence type and device ownership before lending the host reference. Events supplied to completion registration remain valid until signaled. Objects retain their parent device.

Command allocators and lists preserve parent and allocator ownership. The extended command-list descriptor is 16 bytes, aligned to four bytes. Its 160-entry object stores type at 0x10, guest recording state from 0x18 and writable inline storage at 0x40 through 0x95f. Private state starts at 0x960. ResetX occupies slot 139. Close and Reset share serialized state; replacement of an allocator occurs only when native Reset succeeds. Submission retains resources until their execution and fence lifetime permit recycling.

The initial command subset covers global synchronization and supported cache operations, buffer state transitions, copies and compute dispatch. A guest synchronization or cache operation records a GPU barrier; the recording call itself does not wait on CPU. The guest serializes command recording and observes completion before recycling its allocator or mutating backing memory.

`ResourceBarrier` receives a 32-byte discriminated record. Transition and UAV descriptors read only the fields of the selected union member. Resource-specific UAV barriers require an unordered-access-capable native resource, while a null resource denotes a global UAV barrier. Both forms are restricted to direct and compute lists. Unsupported flags and aliasing or split barrier requests are diagnosed before recording.

## Descriptors and resources

Descriptor heap creation validates the base 16-byte descriptor and any supported placement extension. A placed heap requires writable backing memory retained by the guest. Internal storage is released with the last heap reference. A transfer validates device ownership, source and destination ranges, descriptor class and total count before modifying data.

`CreateResourceAtAddress` (slot 133) validates a 64-byte `D3D12_RESOURCE_DESC1` and the associated XMem reservation. The guest address is preserved as the ABI GPU address, with suitable host resources providing the native representation. Copies across mappings preserve CPU aliases and refresh backing before execution. Callers must map the required memory, retain the resource and synchronize updates with GPU completion.

Slots 17, 18 and 19 register CBV, SRV and UAV buffer views. A view is associated with its buffer generation so a stale descriptor fails validation. Guest records are 32 bytes and external records require 8-byte alignment and valid memory. Slots 16 and 11 create root signatures and compute pipelines. The supported compute path accepts host DXBC, contiguous CBV/SRV/UAV tables with ALL visibility and explicit buffers. Active tables are materialized as compact native heaps; the allocator retains resources and bindings until reset.

The descriptor ABI reads the active fields of buffer, 2D texture and 2D array render/depth views, with inactive union storage normalized without dereferencing it. Explicit single-layer texture views require a single-layer resource. Sampler-only root descriptor tables create a native sampler heap without an unused view heap. Standard samplers enforce ordered LOD limits and border components within the supported range when border addressing is selected.

`CreatePlacedShaderResourceView` (slot 70) accepts a buffer declaration and an SRV description with an appended guest address. The resource declaration supplies the buffer width, and the SRV supplies the format, first element, element count, stride, flags and component mapping. The caller supplies readable, four-byte-aligned descriptions and a valid destination record. Checked element arithmetic validates the view within the declared width and XMem range before the adapter writes the 32-byte record. That record holds the effective guest address and buffer shape, so copying it preserves the view without creating a guest resource object. [D3D12 buffer SRV contract](https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ns-d3d12-d3d12_buffer_srv)

A dispatch resolves the view against the current XMem reservation. A containing address-backed resource can supply its GPU buffer and the submission's usual range dependency. Otherwise, the adapter stages just the view's bytes when the queue accepts the work. The queue checks staged reads against pending GPU writes, and the allocator retains native resources through retirement. This route supports buffer SRVs with the same raw, typed and structured formats as ordinary buffer SRVs. Placed texture views and placed UAVs use separate contracts.

## Textures, copies and samplers

`CreateCommittedResource` (slot 27) creates 2D textures and texture arrays in the DEFAULT heap as opaque host resources. The guest supplies no address, so Windows keeps subresource placement and state. Supported requests use one sample, `UNKNOWN` layout and no heap flags. Formats have one plane, except depth stencil textures in the `D24_UNORM_S8_UINT` and `D32_FLOAT_S8X24_UINT` families, which have a depth plane and a stencil plane. Resource flags are `NONE`, `ALLOW_UNORDERED_ACCESS`, `ALLOW_RENDER_TARGET` with or without unordered access, or `ALLOW_DEPTH_STENCIL` with or without `DENY_SHADER_RESOURCE`. The initial state must be allowed by those flags. An optimized clear value requires a render target or depth stencil flag, a typed format in the resource's typeless family, non-NaN colors and, for depth, a depth format and a value from 0 to 1. A zero `MipLevels` publishes the full chain created by the host. `Map` rejects textures. Textures at XMem addresses depend on the XG layouts and return E_NOTIMPL.

`CopyTextureRegion` (command list slot 16) accepts two 48-byte copy locations and records buffer to texture, texture to texture and texture to buffer copies. Before recording it validates ownership, the subresource index, 512-byte placement and 256-byte pitch alignment, footprint size, region bounds and format compatibility: both ends belong to the same DXGI typeless family. Block-compressed formats use 4x4 blocks. Origins, regions and footprint dimensions are block multiples, and a mip smaller than one block counts as a whole block. An XMem source is staged through an upload buffer refreshed when the list is submitted. `CopyBufferRegion` also accepts DEFAULT destinations. Transitions (slot 26) accept DEFAULT buffers and textures with all subresources or a valid subresource index. Both states must be allowed by the resource flags: unordered access, render target and depth states need the matching flag, and shader resource states are refused with `DENY_SHADER_RESOURCE`. A copy that involves a depth stencil texture covers whole subresources, without a region or an origin offset. Subresource indices of two-plane formats include the plane, and each plane is copied with the footprint format the host reports for it.

`GetCopyableFootprints` (device slot 38) reports the host upload footprints, with rows aligned to 256 bytes and subresources to 512 bytes. A missing description or an invalid subresource range reports a total of `UINT64_MAX`, and a misaligned output raises the diagnostic.

The allocator retains native resources referenced by copies, transitions and tables until a successful Reset. The guest may release its reference after recording, and must still complete the fence before resetting the allocator.

SRV and UAV records with the `TEXTURE2D` dimension are materialized when a dispatch is prepared. A texture created with `DENY_SHADER_RESOURCE` refuses shader resource views. Validation covers the mip range, plane slice, component mapping, the view format within the resource typeless family and adapter support for shader loads or typed UAV access.

A null texture view keeps its dimension and typed format in the descriptor table. The adapter materializes a native null resource with bounds appropriate to the view. SRVs keep their component mapping and support 1D, 2D, multisampled 2D, 3D and cube views, including their array forms. UAVs support 1D, 2D and 3D, including array forms for 1D and 2D. Live views use their resource's dimension and range validation. [D3D12 shader resource view contract](https://learn.microsoft.com/en-us/windows/desktop/api/d3d12/nf-d3d12-id3d12device-createshaderresourceview)

`CreateSampler` (device slot 22) validates the 52-byte `D3D12_SAMPLER_DESC`: filter, address modes, anisotropy, comparison function and non-NaN values. The device deduplicates each descriptor for its lifetime and writes a 16-byte record into a registered sampler heap. Root signatures accept sampler tables separately from CBV, SRV and UAV tables. `SetDescriptorHeaps` binds at most one view heap and one sampler heap. Each dispatch compacts its active samplers into a native heap of at most 2,048 entries.

`CreateSamplerX` (device slot 61) accepts the 27-word console sampler description and translates it to the same record. Word 1 and word 2 select the magnification and minification filters (point, linear, anisotropic point or anisotropic linear), word 3 the mip filter (none, point or linear), word 5 the reduction (standard, minimum or maximum), words 6 to 8 the address modes, words 9 and 10 the LOD range, words 11 and 12 two LOD biases that add up, word 13 the maximum anisotropy, word 16 the comparison function and words 17 to 20 the border color. Anisotropic point filtering with an anisotropy of one reads a single texel and becomes a point filter. Without a mip filter the maximum LOD equals the minimum, so the sampler reads one level. Comparison functions from LESS to GREATER_EQUAL make a comparison sampler, other functions keep a standard one. The remaining words are not interpreted. Equivalent console and standard descriptions share one record.

Copy locations and regions must be readable and aligned during the call. The sampler descriptor is read without an alignment requirement. A request outside the supported subset raises diagnostic 0xE0535801 with the corresponding slot.

## Render target and depth views

Device slots 20 and 21 create render target and depth stencil views. A guest RTV or DSV heap uses 128-byte descriptors, and the adapter writes a 32-byte record at the start of each one. The record keeps the resource generation and the 24-byte `D3D12_RENDER_TARGET_VIEW_DESC` or `D3D12_DEPTH_STENCIL_VIEW_DESC`, so a view of a released resource fails when it is used. Creation validates the heap type, handle alignment, the resource flag, `TEXTURE2D` and `TEXTURE2DARRAY` dimensions, mip and array ranges, plane slice zero and adapter support for the format. A render target view format belongs to the resource typeless family. A depth view uses `D32_FLOAT`, `D16_UNORM`, `D24_UNORM_S8_UINT` or `D32_FLOAT_S8X24_UINT`, directly or over the matching typeless format. It accepts the read-only depth flag, and the read-only stencil flag when the format has stencil. Without a description the resource format must be typed. A null resource needs a description and cannot be cleared.

`ClearDepthStencilView` (command list slot 51) and `ClearRenderTargetView` (slot 52) record on direct lists. Each clear materializes the view in a one-entry host heap, which the list keeps until reset, and the allocator retains the texture. Clear rectangles must be non-empty and lie within the mip selected by the view. `ClearDepthStencilView` accepts the depth flag, the stencil flag or both. Depth values range from 0 to 1, a stencil clear needs a format with stencil, and each flag is refused on a view that is read-only for its plane. Binding render targets for draws belongs to command state.

## Frame timing

| Slot | Contract |
| --- | --- |
| 78 | Configures interval in microseconds; zero selects 16,667. |
| 79 | Reports frame events available at each interval. |
| 80 | Waits for an event within a millisecond deadline; timeout returns S_FALSE. |
| 81 | Returns success with zero presentation statistics until presentation is connected. |

## Validation and limitations

Synthetic cases cover independent device lifetimes, feature queries, heap properties, queue and fence identity, resource ownership, list state, descriptor validation, buffer copies and exact compute readback. Texture cases compare every subresource of a mipmapped array released while its submission waits and after an allocator restart, DEFAULT buffer contents across submissions, copies across a typeless family, block-compressed mips, uploads from mapped XMem, point and linear sampling of a selected mip with a typed texture UAV write, and console samplers read against their standard equivalents. Guest pointers must remain live, aligned and accessible during each call and all retained resources must remain valid during in-flight work.

The copy location discriminator selects either the 32-bit subresource index or the placed footprint. A copy between identical subresources of one resource and invalid discriminators are refused. Copy block dimensions are tracked per axis for compressed and packed formats. The hardware kit also exercises a sampler-only compute root and explicit resource/global UAV barriers, including invalid resource and flag cases.

Render target and depth cases clear a whole texture array, one mip and slice with and without a rectangle, a 32-bit depth texture and a 16-bit depth view over a typeless texture, then compare every texel, with the color and 32-bit depth textures released while the submission is in flight. Depth and stencil planes of a `D24_UNORM_S8_UINT` texture are cleared together and separately and copied through the footprints the device reports. 1D, 3D, multisample and video multi-plane textures, console-only depth stencil formats, placed resources, additional command paths, shader translation, native queue selection guarantees and full presentation require further work. The cost of building native descriptor heaps for each dispatch has not been measured. Run the [Graphics suite](VERIFICATION.md) and see the [roadmap](ROADMAP.md).
