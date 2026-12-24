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

## Descriptors and resources

Descriptor heap creation validates the base 16-byte descriptor and any supported placement extension. A placed heap requires writable backing memory retained by the guest. Internal storage is released with the last heap reference. A transfer validates device ownership, source and destination ranges, descriptor class and total count before modifying data.

`CreateResourceAtAddress` (slot 133) validates a 64-byte `D3D12_RESOURCE_DESC1` and the associated XMem reservation. The guest address is preserved as the ABI GPU address, with suitable host resources providing the native representation. Copies across mappings preserve CPU aliases and refresh backing before execution. Callers must map the required memory, retain the resource and synchronize updates with GPU completion.

Slots 17, 18 and 19 register CBV, SRV and UAV buffer views. A view is associated with its buffer generation so a stale descriptor fails validation. Guest records are 32 bytes and external records require 8-byte alignment and valid memory. Slots 16 and 11 create root signatures and compute pipelines. The supported compute path accepts host DXBC, contiguous CBV/SRV/UAV tables with ALL visibility and explicit buffers. Active tables are materialized as compact native heaps; the allocator retains resources and bindings until reset.

## Textures, copies and samplers

`CreateCommittedResource` (slot 27) creates 2D textures and texture arrays in the DEFAULT heap as opaque host resources. The guest supplies no address, so Windows keeps subresource placement and state. Supported requests use one sample, `UNKNOWN` layout, a single-plane format, resource flags `NONE` or `ALLOW_UNORDERED_ACCESS`, no heap flags and no optimized clear value. A zero `MipLevels` publishes the full chain created by the host. `Map` rejects textures. Textures at XMem addresses depend on the XG layouts and return E_NOTIMPL.

`CopyTextureRegion` (command list slot 16) accepts two 48-byte copy locations and records buffer to texture, texture to texture and texture to buffer copies. Before recording it validates ownership, the subresource index, 512-byte placement and 256-byte pitch alignment, footprint size, region bounds and format compatibility: both ends belong to the same DXGI typeless family. Block-compressed formats use 4x4 blocks. Origins, regions and footprint dimensions are block multiples, and a mip smaller than one block counts as a whole block. An XMem source is staged through an upload buffer refreshed when the list is submitted. `CopyBufferRegion` also accepts DEFAULT destinations. Transitions (slot 26) accept DEFAULT buffers and textures with all subresources or a valid subresource index.

The allocator retains native resources referenced by copies, transitions and tables until a successful Reset. The guest may release its reference after recording, and must still complete the fence before resetting the allocator.

SRV and UAV records with the `TEXTURE2D` dimension are materialized when a dispatch is prepared. Validation covers the mip range, plane slice, component mapping, the view format within the resource typeless family and adapter support for shader loads or typed UAV access.

`CreateSampler` (device slot 22) validates the 52-byte `D3D12_SAMPLER_DESC`: filter, address modes, anisotropy, comparison function and non-NaN values. The device deduplicates each descriptor for its lifetime and writes a 16-byte record into a registered sampler heap. Root signatures accept sampler tables separately from CBV, SRV and UAV tables. `SetDescriptorHeaps` binds at most one view heap and one sampler heap. Each dispatch compacts its active samplers into a native heap of at most 2,048 entries.

Copy locations and regions must be readable and aligned during the call. The sampler descriptor is read without an alignment requirement. A request outside the supported subset raises diagnostic 0xE0535801 with the corresponding slot.

## Frame timing

| Slot | Contract |
| --- | --- |
| 78 | Configures interval in microseconds; zero selects 16,667. |
| 79 | Reports frame events available at each interval. |
| 80 | Waits for an event within a millisecond deadline; timeout returns S_FALSE. |
| 81 | Returns success with zero presentation statistics until presentation is connected. |

## Validation and limitations

Synthetic cases cover independent device lifetimes, feature queries, heap properties, queue and fence identity, resource ownership, list state, descriptor validation, buffer copies and exact compute readback. Texture cases compare every subresource of a mipmapped array released while its submission waits and after an allocator restart, DEFAULT buffer contents across submissions, copies across a typeless family, block-compressed mips, uploads from mapped XMem, and point and linear sampling of a selected mip with a typed texture UAV write. Guest pointers must remain live, aligned and accessible during each call and all retained resources must remain valid during in-flight work.

Render target and depth views, 1D, 3D, multi-plane and multisample textures, placed resources, additional command paths, shader translation, native queue selection guarantees and full presentation require further work. The cost of building native descriptor heaps for each dispatch has not been measured. Run the [Graphics suite](VERIFICATION.md) and see the [roadmap](ROADMAP.md).
