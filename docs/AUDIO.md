# Audio compatibility

The three audio adapters provide guest-side buffer allocation, command delivery and CPU signal processing. Each process owns its adapter state. The runner owns process lifetime; playback through the host audio endpoint and complete guest compatibility remain integration work.

| Adapter | Responsibility |
| --- | --- |
| `acphal.dll` | APU address space, SHAPE context allocations and coprocessor control messages. |
| `xapu.dll` | Connection-owned memory, stream commands, real Opus decoding, sample conversion and ordered results. |
| `chad.dll` | DSP connection and stream ownership, partitioned convolution and completion status. |

## APU address space

`ApuCreateHeap` creates a process-local address space once. The cached range starts at `0x10000`; the non-cached range follows the cached extent. Both requested capacities are enforced independently. The addresses are logical device addresses backed by zero-initialized host allocations; they do not represent physical bus addresses or a host cache policy. `ApuAlloc` accepts flags 0 and 1 for the cached range and flag 2 for the non-cached range. Requests use checked size and alignment arithmetic. The device and host indexes are sorted, allowing bounded lookups in either direction and first-fit reuse of address space.

`ApuHeapGetState` takes pool selector 1 or 2 and reports a 20-byte structure with free bytes, allocated bytes, alignment loss, largest free range and allocation count, in that order. Alignment holes remain free and may be reused, so alignment loss is zero. A failed allocation does not reserve address space. `ApuFree` accepts only the base of a guest-owned live allocation. Both maps accept byte offsets inside a live allocation and reject the exclusive end. The caller must retain the allocation while using an address returned by the maps.

`AcpHalAllocateShapeContexts` takes a packed 96-byte structure containing six 32-bit counts, six host pointers and six 32-bit device addresses. The current supported allocation layout uses strides of 32, 256, 256, 16, 64 and 256 bytes with 256-byte alignment. The context arrays are a single ownership group; failed partial allocation rolls back its entire group, and the guest cannot individually free its arrays. The reserved storage does not imply support for all six signal processors. `AcpHalReleaseShapeContexts` releases the group and permits another allocation.

The heap lock guards all mapping indexes, allocation ownership and notification bounds. A notification address must refer to an aligned, live four-byte region. Its backing allocation is retained until the completion store with release ordering, allowing commands to access other APU ranges without holding the index lock. Guests must keep shared buffers valid and synchronize reads and writes to concurrently accessed words.

## Coprocessor control interface

`AcpHalCreate` returns an interface with the six method slots for connect, disconnect, submit, pop message, message count and release. The registry gives ongoing method invocations a live connection reference while release retires it. An interface must not be dereferenced after release. Each connection owns its subscription mask, a bounded FIFO, dropped-message count and monotonic clock. Reconnection starts a new epoch and discards the previous connection's queue. The caller may drain subscribed disconnect messages after disconnection.

The control boundary accepts message registration (2), unregistration (3) and graph registration (1). Graph registration publishes its control completion; it does not execute SHAPE signal graphs. Nonzero command identifiers produce a subscribed command completion. A full subscribed queue counts lost messages and includes the count with the next enqueued message. Time is reported in microseconds modulo 32 bits and command frames use 375 frames per second. Unimplemented hardware operations return `E_NOTIMPL` without publishing a successful completion. The native caller must provide readable command data of the required size and writable output buffers. Unsupported vtable slots return `E_NOTIMPL`.

XMA context processing requires a real packet decoder, correctly synchronized input and output rings, and preservation of decoder state across input segments. Those operations and the other SHAPE processing units are pending; no decoded sample output is substituted for them.

## APU streams

The XApu adapter validates its packed connection request, allocates connection-owned shared memory and returns an opaque, non-reused connection token. The result event is auto-reset. The connection serializes command execution and maintains bounded per-stream admission and FIFO completions. A caller that disconnects must stop using the returned shared-memory and event handles. Every input and output range is checked against the connection-owned region before processing.

Supported modes include real mono and stereo Opus decoding at 48 kHz, Opus followed by pitch conversion, and float PCM conversion. The conversion stage uses linear interpolation and bounded input/output queues. Flush and reset preserve explicit stream lifecycle. Hardware-equivalent filtering, other activation parameters and integrated playback are still unverified.

The [opus-pure 0.2.4](https://crates.io/crates/opus-pure) crate provides the Opus decoder under BSD-3-Clause, upstream revision `5a872390363a86de52ffde9c826a34fd44a5b7e4`. The published package's LICENSE and ATTRIBUTION.md are the upstream notices. No source modifications are needed. The test kit also uses its encoder to generate its fixtures at runtime.

## DSP streams

DSP activations retain their own response and preallocated transform buffers. Each successful submission on a stream is serialized and publishes its completion ticket after output and status are visible. A disconnect prevents further activation while live streams remain owned until deactivation. The caller must stop polling a stream's status before deactivating it.

The supported convolution paths use 512- or 1024-frame mono blocks with overlapping response partitions, a frequency-domain delay line, inverse transform and per-frame gain ramp. The response spectrum excludes the Nyquist bin and the final scheduling tag is handled separately. Stereo organization and other transforms require additional work. Their accepted protocol completions expose `E_NOTIMPL` through the status instead of reporting successful signal processing. Integrated measurement must validate the response scaling and additional formats.

## Verification

The lab's audio suite loads the three built Windows x64 DLLs and runs synthetic checks without a game or audio device. It verifies separate heap budgets, group allocation rollback, address mapping, bounded queues, notification ranges, concurrent lifecycle, Opus sample output, PCM conversion and partitioned convolution against an independent time-domain oracle. It does not establish host audio device behavior or title playback.

```powershell
./dev.ps1 build -Area Engine -Profile Release
../SXNG-Lab/kits/audio/check.ps1 -DllDirectory Engine/target/x86_64-pc-windows-msvc/release
```
