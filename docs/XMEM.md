# XMem

`xmem.dll` exposes the guest memory ABI as Windows x64 system calls. The adapter owns CPU allocation metadata and physical page backing, while the guest owns reservation usage and synchronizes CPU accesses with mapping changes.

| Function | Contract |
| --- | --- |
| XMemAllocDefault, XMemFreeDefault | CPU allocation and deallocation and the supported default graphics address allocation. |
| XMemAlloc, XMemFree | Dispatch to the allocation and release callbacks exported by the guest executable, or use the default path when no pair is installed. |
| XMemVirtualAlloc | CPU virtual allocation and graphics reservations within configured address constraints. |
| XMemVirtualQuery | 64-byte query structure for the current process with guest flags and label zero. |
| XMemIsToolsMemAvailable | Returns false. |
| XMemAllocatePhysicalPages, XMemFreePhysicalPages | Allocate and retire 64 KiB page identifiers. |
| XMemMapPhysicalPages, XMemMapPhysicalPagesScatter | Map, replace or unmap backed pages within registered reservations. |
| XMemGetWorkingSetStatistics, XMemTransferMemory | Logical title allocation accounting and budget transfer when a session budget is configured. Otherwise both return ERROR_NOT_SUPPORTED and preserve caller buffers. |
| SxngConfigureXMemBudget | Host-only configuration of standard and graphics memory limits. |
| SxngQueryXMemStatistics | Host-only allocation, backing and readiness telemetry. |
| SxngValidateGraphicsMapRange | Host-only validation of CPU access to a mapped graphics range or a committed, writable range in a registered private graphics allocation. |
| SxngAliasGraphicsPages | Host-only transaction that aliases mapped pages into tracked graphics reservations without copying their contents. |
| SxngUpdateGraphicsPageMappings | Host-only transaction for consecutive aliases, repeated aliases and unmapping within tracked graphics reservations. |
| SxngCaptureGraphicsWriteRange, SxngValidateGraphicsWriteCapture, SxngPublishGraphicsWriteRange, SxngCancelGraphicsWriteRange | Host-only single-use writeback tickets tied to the generation of a mapped view or a registered private graphics allocation. |
| SxngCaptureGraphicsValue, SxngReadCapturedGraphicsValue, SxngPublishGraphicsValue | Host-only access to aligned 32-bit or 64-bit values in captured graphics memory. |

## Allocation callbacks

The main executable may export `__XMemAllocationHooks__` as a readable, aligned pair of allocation and release pointers. The adapter checks both targets for executable protection before calling them. An export containing two null pointers uses the default path. A malformed pair is rejected. The guest updates the table only when allocation callbacks and their users are quiescent. Default allocation and free entry points stay available to callbacks.

Default allocation accepts the DSP work-memory attributes `0xf0814000` as 64 KiB-aligned CPU storage. These attributes use the same allocation registry and release operation as ordinary CPU memory. They do not register the allocation as a graphics range.

The default allocator accepts the graphics allocator class 128 with the write-combined memory attribute and a 64 KiB or 2 MiB page class. Alignment exponents from 2 through 16 use the selected page class alignment. The host allocation uses the configured graphics address space and is registered for graphics reads. Default free releases only allocations owned by the default allocator. A display resource that consumes memory through the guest callbacks owns that address and the captured release callback until final guest resource release.


## CPU allocation and graphics reservations

The CPU registry records each pointer and its allocation layout. Publication occurs only after metadata allocation succeeds. The mutex serializes registry ownership; frees claim an entry before releasing the corresponding storage. Hook presence is cached for the lifetime of the adapter.

Graphics allocations use Windows placeholders and address constraints. For a supported graphics request without a fixed base, MEM_COMMIT may require adding MEM_RESERVE. Fixed ranges must fall within a registered replaceable reservation. Allocations are released using VirtualFree after dependent views are removed. Committed allocations marked for shared CPU and GPU access can also back read-only graphics views. The adapter checks the recorded allocation base, size and current Windows region identity. It reads through Windows so a decommit or inaccessible page becomes a failed read instead of a fault in the caller. Physical-page write capture still requires a mapped physical view.

The private virtual allocation registry captures the owning range and its native allocation signature before returning an address. Statistics reconcile live ownership and committed bytes using [QueryVirtualMemoryInformation](https://learn.microsoft.com/en-us/windows/win32/api/memoryapi/nf-memoryapi-queryvirtualmemoryinformation). Released ranges and detectably replaced allocations leave the registry. Ordinary private reservations and graphics placeholders have distinct signatures that the adapter compares on the running host. Registration fails if the host cannot establish that distinction.

## Physical pages and aliasing

A page identifier is a frame number increasing in steps of 16 for 64 KiB pages. Batches use host sections with deferred backing via SEC_RESERVE for flags zero, 0x280 and 0x380. Allocation of a graphics pool reserves identifiers and section address capacity. Mapping a subset commits the selected pages, including offsets above 4 GiB. Allocation registers a batch before publishing identifiers; failures preserve input/output data. A bitmap tracks retired pages. Duplicate free requests are tolerated. An existing view retains its backing after its identifier is retired.

Arrays passed to map and scatter calls must remain readable and aligned for the call. A null page array unmaps. In a scatter operation, a zero identifier also unmaps that destination. Mappings validate identifiers and destinations before modification, retain existing equivalent views and coalesce up to 64 contiguous pages from one section. Each view retains an independent backing reference. On host failure the adapter removes newly installed views and attempts to restore affected neighbors.

Equivalent contiguous mappings use a fast path that checks the requested identifiers, host ownership, and current mapping before returning without reinstalling the views. Host region observations reconcile released spans and split reservations while preserving unaffected adjacent views. Region ownership uses allocation bounds and region type. CPU reads additionally require committed, writable mapped pages. A known inaccessible view can be remapped.

The registry mutex serializes reservation, retirement and mapping changes. Guests must synchronize all native memory operations outside the adapter, as well as accesses to affected ranges and adjacent views. Native deallocation followed by a same-shaped replacement of the same memory type may be indistinguishable through the Windows query interface. Section references and identifier retirement protect adapter-managed mappings from premature backing release.

CPU aliasing and GPU residency have distinct lifetimes. Graphics range reads obtain a CPU snapshot under the registry mutex. A backend uploading that snapshot owns the uploaded storage until a fence confirms that GPU work has finished. Direct GPU residency, adapter memory pressure and resource aliasing require the graphics backend's explicit heap and queue synchronization. See [D3D12 residency](https://learn.microsoft.com/en-us/windows/win32/direct3d12/residency) and [DXGI adapter memory information](https://learn.microsoft.com/en-us/windows/win32/api/dxgi1_4/nf-dxgi1_4-idxgiadapter3-queryvideomemoryinfo).

## Graphics writeback

The host can associate deferred CPU publication with a captured graphics range. The Windows x64 calling convention and the following ABI apply.

```c
typedef struct SxngGraphicsWriteSpan {
    size_t offset;
    size_t bytes;
    const void *data;
} SxngGraphicsWriteSpan;

HRESULT SxngCaptureGraphicsWriteRange(size_t address, size_t bytes, uint64_t *token);
HRESULT SxngValidateGraphicsWriteCapture(uint64_t token);
HRESULT SxngPublishGraphicsWriteRange(uint64_t token, const SxngGraphicsWriteSpan *spans, size_t count);
HRESULT SxngCancelGraphicsWriteRange(uint64_t token);
```

Capture requires the entire nonempty range to be readable and writable. Mapped ranges require live physical page identifiers, and the token records the exact view generations and backing page intervals. Each installed view has a unique generation, including reinstalls during recovery. An equivalent mapping request that retains the same native view keeps its generation. For private graphics memory, the token records the registered allocation generation and byte range.

Validation checks the recorded backing identity and confirms the range is still writable. The graphics adapter uses this check before reusing pending GPU-written bytes in a subsequent submission. Publication checks the backing again and consumes the token. Validation leaves the token available and establishes backing identity at the time of the check.

The graphics backend captures before submitting GPU work, obtains the completed CPU-readable payload after the corresponding queue fence, and then publishes. Each nonempty span specifies an offset relative to the captured address, and spans must be sorted by offset and disjoint within the captured byte range. The source descriptors and payload must be valid and stable for the call. Publication stages source bytes before locking the backing registry and checking the entire capture again. A reinstalled mapping, retired physical identifier, stale private allocation or inaccessible page causes validation to fail before the write. The adapter writes the listed spans, preserving unused row padding and other disjoint bytes. Existing physical aliases share the resulting bytes.

Tokens are process-local and single-use. Any publication attempt consumes its token, including failures. Cancel releases an outstanding token without writing; a failed submission or abandoned readback must cancel its ticket. Malformed spans, unknown tokens and stale captures return E_INVALIDARG. Host source read failure returns E_FAIL and allocation failure returns E_OUTOFMEMORY. These failures preserve destination bytes under the adapter's synchronization contract. Capture failures preserve the token output.

Adapter-managed mappings and retirement are serialized with publication. Callers must also synchronize native memory operations and CPU writes outside the adapter. Capture records tracked generations and host-observable memory region state; it cannot detect an externally replaced pagefile mapping with identical region characteristics that was never observed between replacement operations.

## Captured graphics values

```c
HRESULT SxngCaptureGraphicsValue(size_t address, size_t bytes, uint64_t *token);
HRESULT SxngReadCapturedGraphicsValue(uint64_t token, uint64_t *value);
HRESULT SxngPublishGraphicsValue(uint64_t token, uint64_t value);
```

A value capture covers one naturally aligned 32-bit or 64-bit value in mapped physical memory or a registered private graphics allocation. A read checks that the original backing is still live and zero-extends 32-bit values. The host can read the same capture repeatedly until publication consumes it or `SxngCancelGraphicsWriteRange` releases it. Invalid tokens, stale backing and invalid outputs return `E_INVALIDARG`. An inaccessible range can also fail through the Windows memory read. All failures preserve the value output.

## Logical title budget

The host may configure a session's standard and graphics limits in bytes using `SxngConfigureXMemBudget(standard, graphics)`. This configuration is immutable for the process. Repeating the same configuration succeeds and preserves the transferred amount. A zero combined limit or a sum that cannot fit in a native unsigned integer returns E_INVALIDARG.

The guest's 80-byte working-set record uses native 64-bit byte counts. With a configured budget, the reported title limit is the remaining standard budget plus the graphics budget. Title used adds tracked CPU allocation sizes, committed private virtual bytes and the number of held physical pages multiplied by 64 KiB. Live identifiers and mapped retired pages are counted once per physical page regardless of aliases. The GPU-optimal limit equals the configured graphics budget. Fields for tools memory, stack, individual physical-page counters, GPU-optimal usage and kernel pools remain zero until their accounting is implemented.

For transfer kind 0, nonzero requests surrender the requested amount from the standard title budget to the system accounting domain, rounded up to 2 MiB. Transfers exceeding the remaining standard budget fail with ERROR_NOT_ENOUGH_MEMORY. Other nonzero transfer kinds return ERROR_NOT_SUPPORTED; a zero-byte transfer succeeds once configured. Transfers are serialized and change accounting only. The limits are informational and do not enforce allocation quotas. Native working-set residency and real adapter VRAM pressure are separate measurements.

## Host statistics

`SxngQueryXMemStatistics(output, capacity)` accepts a writable, naturally aligned output buffer of at least 136 bytes and returns an HRESULT. The two 32-bit header fields are the structure size (136) and version (1). The fields below follow in order as unsigned 64-bit values.

| Fields | Measurement |
| --- | --- |
| cpu_allocations, cpu_bytes | Active CPU allocations and requested bytes. |
| virtual_allocations, virtual_reserved_bytes, virtual_committed_bytes | Owned private virtual ranges and native reserved and committed bytes. |
| live_physical_pages, held_physical_pages | Published unretired identifiers and unique pages held by live identifiers or surviving aliases. |
| backing_sections, backing_bytes | Unique retained section handles and their total reserved backing capacity. |
| reservations, reserved_bytes | Managed placeholder ranges and their total address coverage. |
| mapped_views, mapped_bytes, ready_bytes | Mapped view count, total mapped address coverage including aliases, and coverage confirmed readable and writable. |
| host_total_physical_bytes, host_available_physical_bytes | Host physical memory counters from [GlobalMemoryStatusEx](https://learn.microsoft.com/en-us/windows/win32/api/sysinfoapi/nf-sysinfoapi-globalmemorystatusex). |

Failures preserve the output buffer. Host range observations are reconciled during a query. Counters reflect the allocation registries at their respective observation points. Callers requiring a stable combined snapshot must synchronize memory operations across those registries.

Run `./dev.ps1 verify -Area Engine -Profile Release -Suite Memory` for the CPU memory acceptance suite, including mapping generations, deferred publication, accounting and budget transfer. The Windows product CI runs this suite against the paired lab revision. The [Graphics suite](VERIFICATION.md) covers native graphics integration, and the lab memory kit provides a separate mapping-latency comparison using synthetic data.
