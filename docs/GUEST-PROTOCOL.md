# Native EXE guest protocol

`sxng-runner run <guest.exe> --state-dir <dir>` validates PE32+ AMD64 and starts a trusted EXE as a native Windows child process. The state directory must already exist. Windows owns image loading, import resolution and native TLS initialization. The runner holds the child and a Job Object configured with `KILL_ON_JOB_CLOSE`. The process is joined during cleanup. The total protocol and exit deadline is eight seconds unless an [installation session](SESSIONS.md#effective-configuration) sets `sessionTimeoutMs`. Guest code runs with the caller's Windows permissions.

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

Successful completion produces schema-1 JSON with `processId`, `guestProcessId`, `guestExitCode`, `guestObservation` and ordered events. Guest exit codes are preserved separately from runner status. Runner exit codes 2-7 represent argument, I/O, architecture, PE, state and launch errors. Code 8 indicates negotiation failure, 10 a protocol failure, 11 a deadline, 12 a supervision failure, 13 an installation that already has an open session and 0 successful completion. With `--trace`, phases `preflight`, `process`, `protocol` and `wait` appear in stderr.

See [verification](VERIFICATION.md) and [Windows Job Objects](https://learn.microsoft.com/en-us/windows/win32/procthread/job-objects).
