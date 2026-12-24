# Gamepad input

`gameinput.dll` (`Engine/compat/input`) exposes `GameInputCreate` and the gamepad subset of the GameInput interfaces. Interface identifiers, method order and structure layouts follow the public Windows SDK header `um/GameInput.h` 10.0.26100.0. `GameInputDeviceInfo` is 328 bytes. The IGameInput, IGameInputReading and IGameInputDevice tables have 22, 25 and 22 entries. Compile-time assertions in `abi.rs` and the lab layout probe pin these values.

| Interface | Supported contract |
| --- | --- |
| IGameInput | Timestamps, current, next, previous and temporal readings, reading and device callbacks, stop and unregister, device lookup by identifier and focus policy. |
| IGameInputReading | Kind, sequence, timestamp, owning device and gamepad state. |
| IGameInputDevice | Device information, status, battery state as unknown and rumble. |

## Sources and lifetime

The adapter hub is process-wide. It is created by the first `GameInputCreate` and stopped when the last IGameInput instance is released. The source is chosen before creation with `SxngInputSelectSource`.

| Source | Slots | Behavior |
| --- | ---: | --- |
| 0, host | 4 | XInput 1.4 user indices. Connected slots are sampled every 2 ms, and empty slots are rescanned once per second. |
| 1, replay | 8 | Synthetic states supplied by `SxngInputReplay*` calls and applied synchronously on the calling thread. |

| Export | Contract |
| --- | --- |
| `SxngInputSelectSource(source)` | 0 or 1. Returns E_ILLEGAL_METHOD_CALL while a hub is active. |
| `SxngInputSetFocus(focused)` | Records host focus for the session. It applies immediately to an active hub and to hubs created later. |
| `SxngInputReplayConnect(slot, state)` | Connects a slot or updates a connected one. A null state is neutral. |
| `SxngInputReplaySubmit(slot, state)` | Submits a new state. Returns GAMEINPUT_E_DEVICE_DISCONNECTED for a disconnected slot. |
| `SxngInputReplayDisconnect(slot)` | Disconnects a slot. |
| `SxngInputReplayRumble(slot, out)` | Reports the vibration that would be sent to the host. |
| `SxngInputDrain(timeout)` | Waits up to `timeout` microseconds for queued callbacks. Do not call it from a callback. |

Replay calls require an active replay hub and return E_ILLEGAL_METHOD_CALL otherwise. Slots outside the source range and invalid states return E_INVALIDARG. A valid state uses only the 14 defined gamepad button bits, triggers in [0, 1] and finite sticks in [-1, 1].

## Devices

Each slot has one device object for the lifetime of the hub. Its identifier is `SXNG`, the source and the slot, followed by zero bytes. The root identifier is the same. Device information uses HID usage 1/5 and the gamepad input kind, Xbox button labels and display name `Gamepad <n>`. Host devices report the Xbox 360 family and low- and high-frequency motors because XInput exposes the Xbox 360 protocol. Replay devices report the virtual family and all four motors. Vendor, product and versions are zero. XInput does not distinguish physical controllers, so identity follows the user index.

Status is Connected, InputEnabled and OutputEnabled (0x7) while connected and zero otherwise.

## Readings

A reading is recorded only when a device's effective state changes. The sequence is global and strictly increasing. Timestamps are microseconds from the performance counter, assigned under the hub lock and never decrease. Simultaneous changes on different devices are therefore ordered by sequence, and a button chord is one state. The history keeps the 512 most recent readings.

| Call | Result |
| --- | --- |
| GetCurrentReading | Most recent reading for the kind and optional device. A disconnected device returns GAMEINPUT_E_DEVICE_DISCONNECTED. A null device selects the most recent reading from any device. |
| GetNextReading, GetPreviousReading | Nearest reading after or before the reference. A reference evicted from the history returns GAMEINPUT_E_REFERENCE_READING_TOO_OLD. |
| GetTemporalReading | Latest reading of the device at or before the timestamp. Future timestamps and times before the retained history return GAMEINPUT_E_TIMESTAMP_OUT_OF_RANGE. A device is required. |

A missing match returns GAMEINPUT_E_READING_NOT_FOUND. Devices from another hub return GAMEINPUT_E_DEVICE_NOT_FOUND, and interface pointers not created by this adapter return E_INVALIDARG.

## Connection and focus

On connection, the adapter publishes the status change and then a reading of the current state, even if it is neutral. On disconnection, a neutral reading is recorded if the last state was not neutral, then the status changes to zero. Held buttons are therefore released before the device disappears. Reconnecting the same slot keeps the device object and identifier, records the new state and turns vibration off until it is requested again.

The default focus policy delivers background input. With GameInputDisableBackgroundInput or GameInputExclusiveForegroundInput, losing focus records a neutral reading for each connected device whose last state was not neutral, withholds host changes and stops vibration. Regaining focus records the current host state if it differs and restores the requested vibration. The guide and share policy bits are accepted and have no effect because no system button source exists.

Identical consecutive states do not create readings. Each distinct replay state creates one. The host source may miss changes shorter than its sampling interval and detects a new controller within the rescan interval.

## Callbacks

Reading callbacks receive every matching reading in sequence order. With a positive analog threshold, a reading is delivered when the buttons change or an analog value differs from the last delivered state by more than the threshold. The first reading for each device is always delivered. Negative or non-finite thresholds are rejected.

Device callbacks are invoked when a bit selected by the status filter changes. Asynchronous enumeration queues current matching devices with previous status zero. Blocking enumeration invokes the callback on the calling thread before registration returns.

Queued callbacks run on the `sxng-input` thread. One dispatch lock serializes all invocations, including blocking enumeration, and the adapter does not hold its state lock while calling guest code. Callbacks may call the adapter again. The reading and device pointers passed to a callback are valid for the call. Callers must use AddRef to keep them.

The queue holds 1024 deliveries. When it is full, the oldest queued reading delivery is discarded, and the next reading delivered to that registration reports `hasOverrunOccurred`. Device status deliveries are not discarded. StopCallback prevents further invocations and removes queued deliveries. UnregisterCallback removes the registration and waits up to the timeout for an invocation on another thread to finish. It returns false for an unknown token or when the wait expires. An invocation on the calling thread does not block unregistration.

## Vibration

SetRumbleState clamps each motor to [0, 1], treats NaN as zero and a null pointer as off, and masks motors the device does not support. The host maps the low- and high-frequency motors to XInput left and right motor speeds scaled by 65535. Requests for a disconnected device are ignored. Output is withheld while focus suppresses input. It is cleared on disconnection and when the hub stops.

## Unsupported operations

The following operations return explicit results: dispatchers, aggregate devices, lookup by object, handle or string, OEM device support, system button and keyboard layout callbacks, force feedback and haptics, and raw device reports or I/O. These return E_NOTIMPL with null outputs and zero tokens. Exclusive raw access returns false. Controller axis, button and switch arrays and the key, touch, mouse, motion, arcade stick, flight stick, racing wheel and UI navigation views report zero or false. Fixed-size states are zero-filled. Battery state reports unknown.

## Ownership and threading

All objects are reference counted with atomic counts and freed on the final Release. Readings retain their device, and device objects retain their information block, so both remain valid after the hub stops. Rumble requests after the hub stops are ignored. The delivery thread is joined when the last instance is released, except when the release happens on a thread that is running a callback; the thread then exits after the callback returns. The module must stay loaded while its objects exist.

The hub lock protects devices, history, registrations and the delivery queue. Lock order is dispatch, then state. XInput sampling runs outside the state lock. Vibration output is applied under it.

Session integration, including source and focus selection from the runner and presentation window, is pending with session capabilities and the service integration task. The [input kit](https://github.com/highlatency504/SXNG/tree/lab/kits/input) verifies the contract with synthetic replay.
