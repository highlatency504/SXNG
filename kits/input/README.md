# Gamepad input

This kit verifies the gamepad adapter `gameinput.dll` with synthetic replay input. It loads the built adapter in one Python process, selects the replay source and drives connection, state, focus and vibration through the adapter's `SxngInput*` exports. `check_session.py` runs complete sessions of a synthetic guest through `sxng-runner` with input profiles. No controller or game data is required.

## Reproduction

From the product root, build the engine. Then run the kit against the output directory.

```powershell
cargo build --manifest-path Engine/Cargo.toml --workspace --locked --release --target x86_64-pc-windows-msvc --target-dir Engine/target
python -B ../SXNG-Lab/kits/input/check_input.py Engine/target/x86_64-pc-windows-msvc/release
python -B ../SXNG-Lab/kits/input/check_session.py Engine/target/x86_64-pc-windows-msvc/release/sxng-runner.exe
```

The suite requires Windows x64 and Python 3.11 or later. When Visual Studio with the C++ x64 tools is installed, I02 compiles `layout_probe.c` against the Windows SDK `GameInput.h` in a temporary directory and compares the structure sizes, field offsets and interface slots. Without MSVC, I02 is skipped; the adapter keeps the same values as compile-time assertions. `check_session.py` requires MSVC to compile `session.c`.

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
| I08 | Replay delivery: 2000 states in queue-sized batches and 1000 states paced at 1 kHz, delivered completely and in order, with latency from reading timestamp to callback. |
| I09 | History eviction, next, previous and temporal readings, and out-of-range errors. |
| I10 | Analog threshold, StopCallback, UnregisterCallback including from its own callback, and blocking and asynchronous enumeration. |
| I11 | Bounded delivery queue: discarded deliveries report one overrun while order is preserved. |
| I12 | Vibration clamping, masking, null parameters, disconnection and reconnection. |
| I13 | Explicit results for unsupported operations and zero-filled views. |
| I14 | Readings and devices remain valid after the last IGameInput instance is released. |
| I15 | Host source lifecycle without a controller dependency. |
| I16 | One interface pointer per reading across current, next, previous and temporal calls and callbacks. |
| I17 | A quiet device keeps its current reading while another device fills its own history. |
| I18 | StopCallback ends a blocking enumeration before the next device. |
| I19 | UnregisterCallback confirms retirement on a new call after an expired wait. |
| I20 | Status changes during a blocking enumeration are delivered after it. |
| I21 | Bounded registrations and continuous status changes with a full queue. |
| I22 | Final release from blocking and asynchronous enumeration callbacks. |
| P01 | Button assignments, unassigned controls and conversion between buttons and triggers. |
| P02 | Dead zones, outer zones, curves, inversion, exchanged sticks and trigger ranges. |
| P03 | Vibration strength. |
| P04 | Keyboard scan codes, extended keys, Pause, Num Lock, repetition, opposite directions and diagonals. |
| P05 | Mouse deflection, smoothing, buttons, wheel notches, sensitivity and inversion. |
| P06 | A controller combined with the keyboard, vibration and controller removal. |
| P07 | Focus loss releases keyboard and mouse and keeps background controller input. |
| P08 | Invalid profiles and sessions without assigned keys. |
| P09 | Host source lifecycle with raw input. |
| H01 | Wired DualSense and DualShock 4 reports: every button, direction, stick range and trigger. |
| H02 | Short and extended Bluetooth reports and unknown report identifiers. |
| H03 | USB wireless adapter with and without a controller. |
| H04 | Slot assignment, removal and reconnection with several controllers. |
| H05 | Vibration reports for both models, wired and wireless, including the checksum. |
| H06 | Vibration refresh, focus and release with the hub. |
| H07 | A PlayStation controller with a profile and keyboard. |
| H08 | Unsupported products, invalid paths and source rules. |
| S01 | The runner profile reaches the guest and unsupported key names are reported. |
| S02 | Sessions without a profile are unchanged, including when the variable is inherited. |
| S03 | Effective profile in the session report. |
| S04 | Rejected documents, before the data directory is touched. |
| S05 | Command line rules. |
| S06 | Real keyboard and mouse events, pointer confinement and its release. |

H01 to H08 connect a message pipe that supplies and receives raw reports, so they cover the production transport without a controller. They do not cover device discovery, which H08 and I15 only exercise for lifecycle.

S06 is skipped unless `check_session.py` receives `--desktop`, because it takes the foreground and moves the pointer for about one second.

## Interactive check

`--build-title <directory>` writes a small synthetic title that draws the state it reads. Add the directory to the launcher library and start it to try controllers, keyboard, mouse and profiles.

```powershell
python -B ../SXNG-Lab/kits/input/check_session.py Engine/target/x86_64-pc-windows-msvc/release/sxng-runner.exe --build-title InputCheck
```

The latency in I08 includes the Python callback transition. The paced phase is the latency figure; the burst phase measures queueing when the consumer is slower than the producer. I08 fails if the paced 99th percentile reaches 20 ms.

## Results

Windows 11 x64, Rust 1.98.1, Python 3.13.1, Release build, five runs: all 39 adapter cases passed. S01 to S05 passed and S06 was not run. The paced 1 kHz delivery latency was p50 68-71 µs, p95 92-96 µs, p99 107-124 µs and maximum 153-255 µs.

## Limitations

Host XInput sampling depends on the connected hardware and is covered only by the lifecycle cases. The preference for XInput over PlayStation controllers in the host source is not covered either. The suite does not measure input from a real controller or the latency of the guest's own frame loop.
