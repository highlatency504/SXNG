# Service integration kit

Synthetic checks across storage, guest memory and graphics. The kit loads its modules from one engine build and reuses the [storage](../storage/), memory and graphics test drivers. It requires Windows x64. Only `check_storage_gpu.py` uses the GPU.

From the laboratory root:

```powershell
python -B kits/service-integration/check_physical_pages.py ../SXNG/Engine/target/release
python -B kits/service-integration/check_storage_memory.py ../SXNG/Engine/target/release
python -B kits/service-integration/check_storage_gpu.py ../SXNG/Engine/target/release
```

`check_physical_pages.py` covers the host calls that retain and map lists of physical pages: list order, shared bytes, retired identifiers, invalid lists and concurrent release. `check_storage_memory.py` covers these cases:

| Case | Coverage |
| --- | --- |
| CPU allocations | File and zlib reads into heap and virtual allocations. |
| Physical views | Reads across scattered 64 KiB pages, verified through an alias, and transfers between mappings. |
| Physical pages | File, zlib and memory requests that name page lists as source or destination, including offsets, reused lists, retired and invalid pages, cancellation and large transfers. |
| Access | Reads into unmapped pages fail their request and the queue continues. |
| Cancellation | Pages remapped after a cancelled read stay untouched. |
| Teardown | Concurrent sessions close their queues and return all pages, reservations and views. |

`check_storage_gpu.py` signals a graphics fence from a storage queue and copies the loaded range on the GPU. The first case submits GPU work after each load completes, for address and page-list destinations. The second case submits GPU work that waits on the fence while the load is still blocked. The graphics adapter currently captures guest memory at submission, so that case reports the gap and is skipped. Use `--require-queued-wait` to make it mandatory.
