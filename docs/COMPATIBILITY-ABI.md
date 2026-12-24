# Compatibility ABI

The optional adapters under `Engine/compat` provide native Windows x64 entry points for the guest ABI. The runner retains session ownership and the PE parser remains independent of the adapters. Each adapter validates its inputs, translates structures at the host boundary and documents unsupported operations.

| Module | Supported initial contract | Remaining work |
| --- | --- | --- |
| d3d12_xs.dll | Graphics address-space setup, root signatures and D3D12.X device objects | Additional device, command, resource and presentation operations |
| xg_xs.dll | Texture layout queries, offsets and supported CPU transfers | Additional swizzles, MSAA and compression |
| xcrdapi.dll | DirectStorage factory and read-only file objects | Queueing and decompression |
| chad.dll | DSP connections, bounded streams, synchronous mono partitioned convolution and completion status | Stereo convolution and additional transforms |
| xapu.dll | Bounded stream command and result queues, Opus decoding, PCM conversion and result events | Hardware-equivalent resampling and integrated playback |
| acphal.dll | Cached and non-cached APU heaps, SHAPE context allocation, coprocessor control messages and XMA2 packet decoding with the optional codec | Frame-exact seeks and loops, other SHAPE processing and integrated playback |
| xmem.dll | CPU allocation, virtual memory and physical page mapping | Integrated GPU residency and visibility |

`D3D12ConfigureVirtualMemoryX` configures the process address range through the internal `SxngConfigureGraphicsAddressSpace` export. The current subset requires zero reserved flags and preserved-memory size. XMem uses the configured interval with Windows placeholder and virtual allocation APIs. Alignment and address limits are validated before allocation, and views own references to their backing sections.

FFI callers retain live objects for every call and provide valid, aligned pointers, writable output slots and readable descriptors. Native COM objects are released through their owning adapter. The D3D12 host module is resolved from System32 and remains loaded while adapter exports may be called.

See [D3D12.X](D3D12X-DEVICE.md), [XMem](XMEM.md), [XG](XG-TEXTURES.md), [DirectStorage](DIRECTSTORAGE.md), [audio](AUDIO.md) and [verification](VERIFICATION.md).
