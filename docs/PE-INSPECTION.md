# PE inspection

`sxng-runner inspect <image>` opens the image read-only and writes UTF-8 JSON to standard output. The launcher consumes the same contract with a 15-second deadline. Inspection never executes the image.

| Exit code | Result |
| --- | --- |
| 0 | Report available |
| 2 | Invalid arguments |
| 3 | I/O failure |
| 4 | Unsupported machine |
| 5 | Invalid or unsupported PE structure |

Schema 1 provides `schemaVersion`, `architecture` (x86_64), `entryPointRva`, `sections`, `imports` and `hasTls`. Each section reports `name`, `virtualAddress`, `virtualSize`, `rawOffset`, `rawSize` and `characteristics`. Imports list direct module names in descriptor order. Diagnostics on standard error contain `schemaVersion`, `phase` and `message`. Phases are `arguments`, `open`, `headers`, `sections`, `entry`, `imports`, `tls` and `stdout`.

The parser supports PE32+ AMD64 images with at most 96 sections and an entry point backed by bytes in an executable section. It verifies file and image ranges, rejects overlapping section ranges and translates addresses through bounded file spans. Up to 4,096 import descriptors and 255 printable ASCII characters per module name are accepted. A TLS directory must contain a readable PE32+ TLS header. Import linking, relocations and TLS initialization are execution responsibilities.

See the [PE specification](https://learn.microsoft.com/en-us/windows/win32/debug/pe-format), [DLL execution ABI](GUEST-EXECUTION.md), [EXE protocol](GUEST-PROTOCOL.md) and [verification guide](VERIFICATION.md).
