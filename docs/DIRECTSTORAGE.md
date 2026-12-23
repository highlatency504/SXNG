# DirectStorage compatibility

`xcrdapi.dll` exposes the Xbox DirectStorage factory ABI and translates file ownership to Windows handles. Factory staging stores its size and defers allocation and scheduling until request execution is implemented.

- `DStorageGetFactory` provides the supported factory IID. `QueryInterface` also accepts IUnknown and retains object identity. Reference operations preserve the static factory across subsequent acquisition.
- `SetStagingBufferSize` supports zero and 32 MiB. A mutex serializes configuration with the file registry. Reconfiguration with a live file fails without changing the configured size.
- `storage_file::open` requires the supported file IID, readable NUL-terminated UTF-16 input and writable output. It opens with `GENERIC_READ` and `FILE_SHARE_READ`. `Close` closes the handle, while the final reference releases the object. `GetHandle` returns a duplicated read-only handle owned by the caller. A mutex serializes duplication and closure; callers retain a reference during each FFI operation.
- `CreateQueue` and `CreateStatusArray` return `E_NOTIMPL` and a null output. Asynchronous queues, scheduling and decompression remain planned.

The synthetic checks cover factory identity and lifetime, staging configuration, read-only access and initialization without worker creation. Run the [Graphics suite](VERIFICATION.md). See the [factory API](https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/system/dstorage/interfaces/idstoragefactoryx/idstoragefactoryx).
