# Storage kit

Synthetic checks for the DirectStorage adapter. The kit generates temporary files and loads `xcrdapi.dll` through its guest ABI. It requires Windows x64 and Python 3.11 or later and uses no GPU.

From the laboratory root:

```powershell
python -B kits/storage/check.py ../SXNG/Engine/target/release
```

| Group | Coverage |
| --- | --- |
| Data | Uncompressed and zlib reads, staging block boundaries, offsets beyond 4 GiB, memory sources, damaged streams and destination guards. |
| Queue | Validation, submission, blocking capacity, notification order, failure scope, error records, cancellation, bounded retries and closing. |
| Pressure | Staging budgets and stalls, retained memory, priority weights, reserved realtime worker and parallel producers. |

Range locks produce real transient read errors, and blocked fence callbacks occupy workers so that scheduling results are exact. Use `--repeat` to look for intermittent failures and `--timeout` to change the watchdog.
