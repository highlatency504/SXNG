# XMem residency and accounting

Run the ABI fixtures and logical budget checks with a Release x64 build of the compatibility DLL.

```powershell
python -B kits/compat-abi/check_xmem.py <xmem.dll>
python -B kits/xmem-residency/check_budget.py <xmem.dll>
```

The ABI driver also starts the budget check in a separate process to verify the unconfigured and configured states independently. It covers CPU and private virtual allocation accounting, physical aliases, retirement, externally released ranges and concurrent title budget transfers.

The same ABI driver exercises deferred writeback publication across page boundaries. It verifies disjoint writes, generation replacement, identifier retirement, inaccessible destinations, invalid descriptors and source buffers, cancellation and concurrent single-use tokens.

## Mapping latency

```powershell
python -B kits/xmem-residency/bench_mapping.py <baseline-xmem.dll> <baseline-xmem.dll>
python -B kits/xmem-residency/bench_mapping.py <baseline-xmem.dll> <candidate-xmem.dll>
```

Use the first run to establish A/A variation on the same host. The second run compares builds. Each process maps 64 pages per operation, checks the contents of every page and discards 50 warmup iterations per operation mode. Equivalent requests retain the existing view. Rotating requests remap the pages to a different ordering. The original ordering is restored before each measurement, outside the measured interval.

The default is five paired rounds with alternating build order and 400 measured operations per mode, per process. The JSON result reports the median of each round's p50 and p99 latency in nanoseconds. Retain the output with the exact build revisions and host configuration when comparing measurements. This workload requires no graphics device or external content.
