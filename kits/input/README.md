# Gamepad input

This kit verifies the gamepad adapter `gameinput.dll` with synthetic replay input. It loads the built adapter in one Python process, selects the replay source and drives connection, state, focus and vibration through the adapter's `SxngInput*` exports. No controller or game data is required.

## Reproduction

From the product root, build the engine. Then run the kit against the output directory.

```powershell
cargo build --manifest-path Engine/Cargo.toml --workspace --locked --release --target x86_64-pc-windows-msvc --target-dir Engine/target
python -B ../SXNG-Lab/kits/input/check_input.py Engine/target/x86_64-pc-windows-msvc/release
```

The suite requires Windows x64 and Python 3.11 or later. When Visual Studio with the C++ x64 tools is installed, I02 compiles `layout_probe.c` against the Windows SDK `GameInput.h` in a temporary directory and compares the structure sizes, field offsets and interface slots. Without MSVC, I02 is skipped; the adapter keeps the same values as compile-time assertions.

## Cases

| Case | Verifies |
| --- | --- |
| I01 | Device information layout, identifiers, labels and display name, plus QueryInterface on all three interfaces. |
| I02 | Layout and interface slots against the public header. |
| I03 | Source selection rules, slot and state validation, and disconnected-slot errors. |
| I04 | Disconnect and reconnect: status callbacks, neutral release reading, device identity and exact buttons and axes before and after reconnection. |
| I05 | Focus loss under the default and background-disabling policies, withheld input, neutral reading and restored state and vibration. |
| I06 | Repetition: identical states coalesce, and 200 alternating presses are delivered in order. |
| I07 | Four devices submitting concurrently from four threads: unique ordered sequences, non-decreasing timestamps, per-device order, final states and button chords. |
| I08 | Replay delivery: a 2000-state burst and 1000 states paced at 1 kHz, delivered completely and in order, with latency from reading timestamp to callback. |
| I09 | History eviction, next, previous and temporal readings, and out-of-range errors. |
| I10 | Analog threshold, StopCallback, UnregisterCallback including from its own callback, and blocking and asynchronous enumeration. |
| I11 | Bounded delivery queue: discarded deliveries report one overrun while order is preserved. |
| I12 | Vibration clamping, masking, null parameters, disconnection and reconnection. |
| I13 | Explicit results for unsupported operations and zero-filled views. |
| I14 | Readings and devices remain valid after the last IGameInput instance is released. |
| I15 | Host source lifecycle without a controller dependency. |

The latency in I08 includes the Python callback transition. The paced phase is the latency figure; the burst phase measures queueing when the consumer is slower than the producer. I08 fails if the paced 99th percentile reaches 20 ms.

## Results

Windows 11 x64, Rust 1.98.1, Python 3.13.1, Release build, three runs: all 15 cases passed, and the Debug build also passed. The paced 1 kHz delivery latency was p50 69-71 µs, p95 90-94 µs, p99 130-146 µs and maximum 266-854 µs. The 2000-state burst completed in 123-144 ms.

## Limitations

Host XInput sampling depends on the connected hardware and is covered only by the lifecycle case. The suite does not measure input from a real controller or the latency of the guest's own frame loop.
