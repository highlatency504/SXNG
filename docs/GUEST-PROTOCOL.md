# Native EXE guest protocol

`sxng-runner run <guest.exe> --state-dir <dir>` validates PE32+ AMD64 and starts a trusted EXE as a native Windows child process. The state directory must already exist. Windows owns image loading, import resolution and native TLS initialization. The runner holds the child and a Job Object configured with `KILL_ON_JOB_CLOSE`. The process is joined during cleanup. The total protocol and exit deadline is eight seconds unless an [installation session](SESSIONS.md#effective-configuration) sets `sessionTimeoutMs`. Guest code runs with the caller's Windows permissions.

## Module resolution

The [compatibility modules](COMPATIBILITY-ABI.md) are distributed in the directory of `sxng-runner.exe`. An EXE guest inherits that directory as its DLL directory through `SetDllDirectoryW`, and the runner clears the setting as soon as the process exists. Windows then searches the guest directory, the runner directory, the system directories and the absolute entries of `PATH`. A module beside the guest therefore takes precedence over the one supplied by SXNG. The guest's current directory is its own directory, and Windows omits it as a separate search step while a DLL directory is set.

`sxng-runner link <guest.exe|guest.dll>` reports the import graph without executing the image. Each entry of `modules` holds `name`, `importedBy`, `source`, `delayed`, `missingSymbols` and, for a file that cannot be parsed, `unreadable`.

| Source | Meaning |
| --- | --- |
| `application` | Found beside the EXE guest |
| `compatibility` | Found beside the runner |
| `system` | Found in the system or Windows directory |
| `environment` | Found through `PATH` |
| `apiSet` | API set contract resolved by Windows; its symbols are not checked |
| `missing` | Not found |

Imports of application and compatibility modules are followed. Those of other modules are not. `delayed` marks delay-loaded modules and everything reached only through them; Windows does not need them to start the guest, so load diagnostics omit them. The report reads import, delay import and export tables, so dynamically requested modules, forwarder targets, manifests and the known DLL list are outside its scope. The analysis accepts at most 1,024 module references and 65,536 symbols per image.

When Windows cannot load a guest, the runner exits with code 7 and phase `load`. The message contains the Windows status and up to 16 missing modules, unusable files or missing symbols, each with the module that requires it. The runner sets `SEM_FAILCRITICALERRORS`, which the guest inherits, so a load failure returns to the caller instead of opening a dialog. A guest that ends before completing the protocol for another reason produces code 10 with its exit status.

## Wire contract v1

The EXE writes requests to stdout and reads responses from stdin. Each frame has a four-byte little-endian body length. Requests begin with a one-byte opcode. Responses begin with a four-byte status, using the [guest ABI status codes](GUEST-EXECUTION.md). Error responses contain status only. All integers use little endian.

| Opcode | Request body after opcode | Success payload |
| --- | --- | --- |
| 0 | ASCII `SXNG`, version u16 (1), required service mask u64 | Available service mask u64 |
| 1 | Empty | Session monotonic time u64, nanoseconds |
| 2 | File mode u32, ASCII name | Handle ID u32 |
| 3 | Handle ID u32, length u32 | Bytes read |
| 4 | Handle ID u32, bytes | Bytes written u32 |
| 5 | Handle ID u32 | Empty |
| 6 | Marker u32, observed value u64 | Empty |

Service bits 0 and 2 represent clock and file I/O. The [service catalog](SESSIONS.md#service-catalog) defines both masks. Unknown required bits are rejected. The guest waits for each response and reserves both streams for the protocol. `wire::serve` accepts a greeting and at most 1,024 subsequent requests, including completion. Requests span 1 to 65,541 bytes. File services use the [DLL ABI limits](GUEST-EXECUTION.md#session-files). Remaining open files close before completion is acknowledged.

Successful completion produces schema-1 JSON with `processId`, `guestProcessId`, `guestExitCode`, `guestObservation` and ordered events. Guest exit codes are preserved separately from runner status. Runner exit codes 2-7 represent argument, I/O, architecture, PE, state and [load](#module-resolution) errors. Code 8 indicates negotiation failure, 10 a protocol failure, 11 a deadline, 12 a supervision failure, 13 an installation that already has an open session and 0 successful completion. With `--trace`, phases `preflight`, `process`, `protocol` and `wait` appear in stderr.

The [end-to-end kit](https://github.com/highlatency504/SXNG/tree/lab/kits/end-to-end) covers module resolution, load diagnostics and a complete synthetic session. See [verification](VERIFICATION.md) and [Windows Job Objects](https://learn.microsoft.com/en-us/windows/win32/procthread/job-objects).
