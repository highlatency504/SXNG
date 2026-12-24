# DirectStorage compatibility

`xcrdapi.dll` exposes the console DirectStorage ABI. It reads files and memory, decompresses RFC 1950 streams on the CPU and reports completion through status arrays, fences and events. The contract follows the public [DirectStorage reference](https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/system/dstorage/dstorage_members) and [overview](https://learn.microsoft.com/en-us/gaming/gdk/docs/features/console/storage/directstorage/directstorage-overview).

## Supported requests

| Source | Transformation | Result |
| --- | --- | --- |
| File | None | Overlapped reads directly into the destination in blocks of up to 4 MiB. |
| File | Zlib | Reads through the staging budget, inflates in a private window and copies to the destination. |
| Memory | None or zlib | Copied or inflated on the CPU. Requires a realtime memory queue. |
| Any | BCPack or swizzle | Fails with `E_NOTIMPL`. |

A destination or memory source can be an address or a list of [physical pages](XMEM.md#retained-physical-pages).

A request also fails with `E_INVALIDARG` when a reserved bit is set, its source type differs from the queue, a size is zero, uncompressed sizes differ, a compressed file offset is not aligned to 16 bytes, address ranges overlap or resident buffers exceed 1 GiB. `IntermediateSize` is ignored without BCPack. Bytes after the end of a compressed stream are ignored; a stream that is truncated, damaged or does not fill the destination exactly fails with `ERROR_INVALID_DATA`.

Enqueue methods return no result, so an invalid request occupies its queue position and fails there.

## Queues and notification

- Capacity is 128 to 8192 entries, with one slot reserved. An entry holds its slot until it retires. Enqueueing into a full queue blocks.
- Work starts on `Submit`, or when half of the capacity has been enqueued since the last submission. `AutoSubmitDisabled` removes the second trigger, and `RequestCountUntilAutoSubmit` is then zero.
- Requests start in queue order and may run concurrently. Entries retire in queue order: a status, fence or event is written only after every earlier entry finished and its bytes are visible to the CPU.
- A status receives the first failure since the previous status or fence, or `S_OK`. A failed request does not hold back later entries. An event does not clear the pending failure.
- `CancelRequestsWithTag` completes matching requests that have not started and stops running ones at the next block. Cancelled requests count as successful, and their destination contents are undefined.
- Every failure increments the error record, stores the first failure in full and sets the manual-reset error event. `RetrieveErrorRecord` clears both. A failed `EnqueueSetEvent` is reported as a signal command with a null fence.
- `Close` submits remaining entries and blocks until they retire; later enqueues are discarded. The final `Release` closes the queue. File `Close` blocks until submitted reads finish, and requests submitted afterwards fail with `ERROR_INVALID_HANDLE`.

The guest keeps source and destination addresses, and any request name, valid until the request completes. The kernel checks every access to these ranges, so an inaccessible page fails the request with `ERROR_NOACCESS`. Part of the destination may already be written. Fences are retained and event handles are duplicated while they are queued.

## Physical pages

`DestinationIsPhysicalPages` and `SourceIsPhysicalPages` select an array of 64 KiB page numbers and a 16-bit offset into the first page. The array holds as many entries as the offset and size need. Physical sources apply to memory requests; a file request that sets the flag is invalid.

- The enqueue call reads the array and retains its pages. The guest can then reuse the array and retire or remap the pages; the request still writes to the original backing.
- A null, unaligned or unreadable array and an unknown or retired page fail the request with `E_INVALIDARG`.
- Pages may be scattered and need no guest mapping. Existing mappings of the same pages observe the bytes.
- The adapter releases the pages after the request retires. Cancelled and discarded requests release them too.
- Overlap between page lists, or between a page list and an address, is not detected and leaves unspecified bytes.
- An error record reports the address of the array.

The array lifetime is not part of the public reference. Reading it during enqueue is valid for both possible rules.

## Scheduling

Six to nine workers start with the first submission and serve all queues. One worker is reserved for realtime queues, so decompression from memory progresses while file reads are saturated. Weighted fair queueing charges source bytes at 100, 10, 1 and 1 for low, normal, high and realtime priority. The module stays loaded once workers exist.

Transient read errors, such as a lock conflict or resource exhaustion, are retried up to eight times with exponential delays totalling 255 ms. Other errors fail immediately.

## Budgets and observation

`SetStagingBufferSize` accepts 0, 16, 20, 24, 28 or 32 MiB while no queue or file exists. The budget covers leased and retained blocks. A worker leases at most one block of up to 4 MiB and waits when the budget is exhausted. Idle blocks are released with the last queue or file. Each worker also keeps 320 KiB for its inflation window and memory input, outside the staging budget. A zero budget rejects compressed file reads with `E_UNEXPECTED`; other requests do not use staging.

`GetStats` reports queues, submitted and running requests, bytes, storage requests, retries, decompression, staging stalls, open files, current and peak memory for staging and workers, and errors. Counters cover the process lifetime. Virtual disks are reported as zero.

## Interface identity

The factory and file accept their known IIDs and `IUnknown`. The public reference does not list the IIDs of queues and status arrays, so each object accepts the IID passed at creation and `IUnknown`; querying a queue for a different interface version returns `E_NOINTERFACE`.

Method order for queues and status arrays, the 128 and 8192 capacity limits and the 64-character name limit follow the public Windows DirectStorage ABI. This order is an assumption for the console interfaces until a guest confirms it. The factory slots for `SetCpuAffinity` and `SetDebugFlags` share one handler that returns `S_OK`: affinity and debug flags are accepted and have no effect.

## GPU destinations

This contract is the input for GPU destinations.

1. A destination is CPU-writable memory. The adapter only writes to it: inflation keeps its history in the worker window, so write-combined mappings need no extra staging.
2. The graphics adapter captures guest memory when command lists are submitted. GPU work submitted after the storage fence completes reads the new bytes. Work submitted earlier with a queued wait on that fence reads the previous bytes until the adapter defers its capture.
3. Transformations apply in the order inflate, BCPack, swizzle. `IntermediateSize` is the BCPack stream size when both decompressors are used.
4. The owner of GPU residency must receive the written address range after the last byte is stored and before the queue retires the request. A later fence signal then makes the range usable by GPU work that waits on it.
5. A failed or cancelled request publishes its whole destination range as undefined.

## Verification

Build the engine, then run the synthetic kits from the laboratory checkout:

```powershell
python -B kits/storage/check.py <engine target directory>
python -B kits/service-integration/check_storage_memory.py <engine target directory>
```

The storage kit covers expected bytes, damaged streams, validation, ordering, cancellation, retries, closing, staging pressure, priorities and parallel producers. The service integration kit covers guest allocations, mapped views and physical pages, and includes a separate GPU check. The [Graphics suite](VERIFICATION.md) covers factory identity and file ownership.
