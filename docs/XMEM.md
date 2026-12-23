# XMem

`xmem.dll` exposes the guest memory ABI as Windows x64 system calls. The adapter owns CPU allocation metadata and physical page backing, while the guest owns reservation usage and synchronizes CPU accesses with mapping changes.

| Function | Contract |
| --- | --- |
| XMemAllocDefault, XMemFreeDefault | CPU allocation and deallocation. Attribute bits 24-28 encode alignment exponent 0 or 2-16. Minimum alignment is 16 bytes. |
| XMemAlloc, XMemFree | Default allocation path when `__XMemAllocationHooks__` is absent. A custom hook path returns ERROR_NOT_SUPPORTED. |
| XMemVirtualAlloc | CPU virtual allocation and graphics reservations within configured address constraints. |
| XMemVirtualQuery | 64-byte query structure for the current process with guest flags and label zero. |
| XMemIsToolsMemAvailable | Returns false. |
| XMemAllocatePhysicalPages, XMemFreePhysicalPages | Allocate and retire 64 KiB page identifiers. |
| XMemMapPhysicalPages, XMemMapPhysicalPagesScatter | Map, replace or unmap backed pages within registered reservations. |
| XMemGetWorkingSetStatistics, XMemTransferMemory | Explicit unsupported result, preserving caller buffers. |

## CPU allocation and graphics reservations

The CPU registry records each pointer and its allocation layout. Publication occurs only after metadata allocation succeeds. The mutex serializes registry ownership; frees claim an entry before releasing the corresponding storage. Hook presence is cached for the lifetime of the adapter.

Graphics allocations use Windows placeholders and address constraints. For a supported graphics request without a fixed base, MEM_COMMIT may require adding MEM_RESERVE. Fixed ranges must fall within a registered replaceable reservation. Allocations are released using VirtualFree after dependent views are removed.

## Physical pages and aliasing

A page identifier is a frame number increasing in steps of 16 for 64 KiB pages. Batches use host sections with deferred backing via SEC_RESERVE for supported flags. Allocation registers a batch before publishing identifiers; failures preserve input/output data. A bitmap tracks retired pages. Duplicate free requests are tolerated. An existing view retains its backing after its identifier is retired.

Arrays passed to map and scatter calls must remain readable and aligned for the call. A null page array unmaps. In a scatter operation, a zero identifier also unmaps that destination. Mappings validate identifiers and destinations before modification, retain existing equivalent views and coalesce up to 64 contiguous pages from one section. Each view retains an independent backing reference. On host failure the adapter removes newly installed views and attempts to restore affected neighbors.

The registry mutex serializes reservation, retirement and mapping changes. Guests synchronize access to affected ranges and their neighbors during updates. CPU aliasing and GPU residency have distinct lifetimes; GPU visibility and resource aliasing require explicit queue synchronization and fences.

The [Graphics suite](VERIFICATION.md) checks CPU allocation, address constraints, page reservation, aliasing, remapping, rollback and supported transfers.
