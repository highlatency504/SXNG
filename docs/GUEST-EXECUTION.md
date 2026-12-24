# In-process guest execution

`sxng-runner run <guest.dll> --state-dir <dir>` validates a native PE32+ AMD64 DLL and loads it with `LoadLibraryExW` using `LOAD_LIBRARY_SEARCH_USER_DIRS` and `LOAD_LIBRARY_SEARCH_SYSTEM32` for dependencies. The runner directory is the only user directory, so [compatibility modules](GUEST-PROTOCOL.md#module-resolution) beside the runner resolve before system libraries. The state directory must already exist. The guest and dependencies are trusted native code sharing the runner's address space and permissions. Windows performs native TLS and DLL initialization.

## ABI v1

Both exports use the Windows x64 system ABI.

| Export | Signature |
| --- | --- |
| `sxng_guest_required_services_v1` | `uint64_t WINAPI (void)` |
| `sxng_guest_entry_v1` | `uint32_t WINAPI (const SxngServicesV1 *, SxngObservationV1 *)` |

`SxngServicesV1` contains an opaque context followed by function pointers in order for `monotonic_ns`, `thread_start`, `thread_wait`, `file_open`, `file_read`, `file_write` and `file_close`. `SxngObservationV1` contains `process_id` (u32), `marker` (u32) and `value` (u64). Service mask bits 0, 1 and 2 select the clock, threads and files. Unsupported required bits prevent entry.


Service table entries use the following C-equivalent signatures.

| Service | Signature |
| --- | --- |
| `monotonic_ns` | `uint64_t WINAPI (void *context)` |
| `thread_start` | `uint32_t WINAPI (void *context, ThreadEntry entry, uint64_t argument, uint32_t *id)` |
| `thread_wait` | `uint32_t WINAPI (void *context, uint32_t id, uint32_t timeout_ms, uint32_t *exit_code)` |
| `file_open` | `uint32_t WINAPI (void *context, const uint8_t *name, uint32_t length, uint32_t mode, uint32_t *id)` |
| `file_read` | `uint32_t WINAPI (void *context, uint32_t id, uint8_t *buffer, uint32_t length, uint32_t *transferred)` |
| `file_write` | `uint32_t WINAPI (void *context, uint32_t id, const uint8_t *buffer, uint32_t length, uint32_t *transferred)` |
| `file_close` | `uint32_t WINAPI (void *context, uint32_t id)` |

| Status | Meaning |
| --- | --- |
| 0 | Success |
| 1 | Invalid argument |
| 2 | Invalid or consumed identifier |
| 3 | I/O or service failure |
| 4 | Deadline exceeded |
| 5 | Resource exhausted |
| 6 | Incorrect caller thread |
| 7 | Unsupported path |
| 8 | Destination already exists |
| 9 | File missing |
| 10 | Access denied |

`monotonic_ns` returns the elapsed nanoseconds of the session clock. Other services return status and populate outputs on success. IDs are opaque and allocated once per session.

## Threads and TLS

`ThreadEntry` is `uint32_t (WINAPI *)(uint64_t)`. Up to eight pending worker threads are supported. Windows initializes thread TLS and invokes DLL attach and detach notifications. An operation is called on the entry thread; worker calls return status 6, or 0 for clock readings. Waiting accepts 0-30,000 milliseconds. Deadline expiry retains the ID for retry, while completion returns the worker exit code and consumes the ID. Pending workers must terminate cooperatively before the module is released.

## Session files

File open modes are 1 for an existing read-only file and 2 for exclusive creation with reading and writing. A name is 1-64 ASCII bytes, starts with an alphanumeric character and contains only alphanumeric, period, underscore or hyphen characters. Trailing periods, device names, path components, reparse points and files with multiple hard links are rejected. The state directory is retained by handle and `NtCreateFile` resolves file names relative to that handle. Creation conflicts preserve existing data. The session permits 32 open files and transfers of at most 65,536 bytes per call; read returns zero bytes at EOF or for a zero-length request.

## Ownership and diagnostics

The inspected image remains open with read sharing throughout execution. `Module` owns the DLL reference and its export pointers are valid while the module lives. The table, observation, FFI input buffers and writable output buffers must be aligned, accessible and valid for each call. `file_read` stages initialized bytes before copying the actual transfer lengths. Worker code and argument data remain valid until joined. Cleanup joins workers, closes session files and releases the module.

The runner writes a schema-1 JSON report containing `processId`, `guestExitCode`, `guestObservation` and events. Events record validation, module loading, entry, clock access, return, resource cleanup and module release. Exit codes 2-5 match [PE inspection](PE-INSPECTION.md); 6 is state or host failure, 7 loading failure, 8 missing export or required service and 9 unload failure. Zero indicates successful return and report generation. Native exceptions follow Windows process behavior. With `--trace`, stderr reports `preflight`, `load`, `link`, `guest`, `cleanup` and `unload`.

See the [EXE protocol](GUEST-PROTOCOL.md) and [verification guide](VERIFICATION.md).
