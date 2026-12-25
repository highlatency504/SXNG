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
| 0, host | 4 | XInput 1.4 user indices, or [PlayStation controllers](#playstation-controllers), plus keyboard and mouse when the [input profile](#input-profile) assigns keys. Connected controllers are sampled every 2 ms, and empty indices are rescanned once per second. |
| 1, replay | 8 | Synthetic states supplied by `SxngInputReplay*` calls and applied synchronously on the calling thread. |

| Export | Contract |
| --- | --- |
| `SxngInputSelectSource(source)` | 0 or 1. Returns E_ILLEGAL_METHOD_CALL while a hub is active. |
| `SxngInputSetFocus(focused)` | Records session focus. It applies immediately to an active hub and to hubs created later. |
| `SxngInputReplayConnect(slot, state)` | Connects a slot or updates a connected one. A null state is neutral. |
| `SxngInputReplaySubmit(slot, state)` | Submits a new state. Returns GAMEINPUT_E_DEVICE_DISCONNECTED for a disconnected slot. |
| `SxngInputReplayDisconnect(slot)` | Disconnects a slot. |
| `SxngInputReplayRumble(slot, out)` | Reports the vibration that would be sent to the host. |
| `SxngInputReplayKey(make, flags, vkey)` | Supplies one keyboard event with the fields of `RAWKEYBOARD`. |
| `SxngInputReplayMouse(event, elapsed)` | Supplies one mouse event and then advances mouse and wheel time by `elapsed` microseconds. The event holds the button flags, wheel data and relative motion of `RAWMOUSE` as four 32-bit integers. A null event only advances time. |
| `SxngInputReplayDevice(path, vendor, product, input, output)` | Connects a report stream, such as a message pipe, as a PlayStation controller with the given input and output report lengths. It uses the same transport as host controllers and takes the lowest free slot. |
| `SxngInputDrain(timeout)` | Waits up to `timeout` microseconds for queued callbacks. Do not call it from a callback. |

Replay calls require an active replay hub and return E_ILLEGAL_METHOD_CALL otherwise. Keyboard and mouse replay also requires a profile that assigns at least one key. Slots outside the source range and invalid states return E_INVALIDARG. A valid state uses only the 14 defined gamepad button bits, triggers in [0, 1] and finite sticks in [-1, 1].

## Input profile

The runner accepts `--input-profile <file>` for a session with an [installation](SESSIONS.md#runner-commands). It validates the document before touching the installation and passes the effective profile to the guest process in the `SXNG_INPUT_PROFILE` environment variable. The adapter reads the variable when it creates the hub. Without a profile, controller states reach the guest unchanged and keyboard and mouse are not read. `GameInputCreate` returns E_INVALIDARG for an invalid variable.

The document is UTF-8 JSON of at most 64 KB with `schemaVersion` 1. Every other field is optional and unknown fields are rejected. Percentages are integers.

| Field | Content | Default |
| --- | --- | --- |
| `buttons` | Guest control to physical control, or null to leave the guest control without a source. | Each control reads itself |
| `swapSticks` | Exchanges the physical sticks before their curves apply. | `false` |
| `leftStick`, `rightStick` | `deadZone` 0-50, `outerZone` 60-100, `curve` `linear`, `precise` or `fast`, `invertX` and `invertY`. | 0, 100, `linear`, no inversion |
| `leftTrigger`, `rightTrigger` | `start` 0-50 and `end` 60-100. | 0 and 100 |
| `vibration` | Strength of `grips` and `triggers`, 0-100. | 100 |
| `keys` | Guest control to key, mouse button or wheel direction, or null. | None |
| `mouse` | `sensitivity` 10-400 and `invertY`. | 100, `false` |

Controls are `a`, `b`, `x`, `y`, `up`, `down`, `left`, `right`, `leftBumper`, `rightBumper`, `leftTrigger`, `rightTrigger`, `leftStick`, `rightStick`, `view` and `menu`. `keys` also accepts `moveUp`, `moveDown`, `moveLeft` and `moveRight` for the left stick. Key names are the physical `KeyboardEvent.code` values, such as `KeyW` or `Numpad8`, so an assignment keeps its position on every keyboard layout. `Mouse0` to `Mouse4` follow the `MouseEvent.button` order, and `WheelUp` and `WheelDown` name the wheel. Names outside the supported set have no effect and appear in the session report as `ignoredKeys`.

- **Buttons.** A trigger assigned to a button presses it from half of its travel. A button assigned to a trigger produces full travel.
- **Sticks.** The response is radial. Travel between the dead zone and the outer zone is scaled to [0, 1] and raised to 1 for `linear`, 1.8 for `precise` or 0.6 for `fast`. Direction is preserved.
- **Triggers.** Travel between `start` and `end` is scaled to [0, 1].
- **Vibration.** `grips` scales the low- and high-frequency motors and `triggers` the trigger motors.

## Keyboard and mouse

Assigned keys and mouse input belong to slot 0, which stays connected for the lifetime of the hub. A controller attached to the same slot is combined with them: buttons are united, the larger trigger value applies and each stick follows the source with the larger deflection. With keys assigned, physical controllers take the lowest free slot in connection order instead of their XInput index. Vibration requires a controller in the slot.

- **Keyboard.** Scan codes identify keys, including the extended prefix, Pause and Num Lock. Opposite directions cancel and diagonals are normalized to unit length.
- **Mouse.** Relative motion drives the right stick. At a sensitivity of 100, 2,000 counts per second produce full deflection. A 16 ms exponential filter smooths the motion, and a deflection below 1 % returns to zero.
- **Wheel.** Each notch presses its control for 40 ms and releases it for 40 ms. Up to four notches are queued in each direction.

Host events arrive through Windows raw input on a dedicated thread with a message-only window. Keyboard and mouse only act while the session has focus and the foreground window belongs to the guest process, regardless of the focus policy selected by the guest. A mouse button must first be pressed inside the client area of that window. The mouse starts to act after the first assigned key or button. From then on the pointer is confined to the client area. Losing focus releases all keys, stops the mouse and frees the pointer until the next assigned press. The adapter does not hide the pointer, which belongs to the owner of the presentation window.

Raw input registration is unique per process and device class. A guest that registers its own keyboard or mouse raw input replaces the adapter's registration.

## PlayStation controllers

The host source reads DualShock 4, its USB wireless adapter, DualSense and DualSense Edge directly through HID, over USB or Bluetooth. A dedicated thread looks for new controllers once per second and reads their reports as they arrive.

| Guest control | PlayStation control |
| --- | --- |
| A, B, X, Y | Cross, circle, square, triangle |
| View, Menu | Share or Create, Options |
| Bumpers, triggers, stick buttons | L1 and R1, L2 and R2 analog travel, L3 and R3 |

- **Selection.** PlayStation controllers are used while no XInput controller is connected. Remapping tools expose a PlayStation controller as an additional XInput controller, and reading both would duplicate its input. Connecting an XInput controller releases the slots of the PlayStation controllers, and they return when the last one is removed. They take the lowest free slot in connection order.
- **Sharing.** Controllers are opened in shared mode. A controller that another program opened exclusively is retried once per second. If write access is denied, the controller works without vibration.
- **Reports.** Over Bluetooth, controllers start with a short report and may switch to the extended one after another program or the first vibration request configures them. Both are supported. Unknown report identifiers are ignored.
- **Vibration.** The low- and high-frequency motors map to the left and right motors. Active vibration is sent again every two seconds and stops when the hub ends. Bluetooth reports carry the required CRC-32. Light bars, adaptive triggers, touch and motion sensors are not used.

Report offsets were checked against the published descriptions of the two controllers in the [Chromium gamepad source](https://chromium.googlesource.com/chromium/src/+/main/device/gamepad/dualshock4_controller.cc) and the [DualSense report explorer](https://github.com/nondebug/dualsense). No code from either project is included.

## Devices

Each slot has one device object for the lifetime of the hub. Its identifier is `SXNG`, the source and the slot, followed by zero bytes. The root identifier is the same. Device information uses HID usage 1/5 and the gamepad input kind, Xbox button labels and display name `Gamepad <n>`. Host devices report the Xbox 360 family and low- and high-frequency motors because XInput exposes the Xbox 360 protocol. Replay devices report the virtual family and all four motors. Vendor, product and versions are zero. XInput does not distinguish physical controllers, so identity follows the slot.

Status is Connected, InputEnabled and OutputEnabled (0x7) while connected and zero otherwise.

## Readings

A reading is recorded only when a device's effective state changes. The sequence is global and strictly increasing. Timestamps are microseconds from the performance counter, assigned under the hub lock and never decrease. Simultaneous changes on different devices are therefore ordered by sequence, and a button chord is one state. Each device keeps its 512 most recent readings, so activity on one device does not discard the readings of another. A reading is one object: every call and callback that returns it supplies the same interface pointer.

| Call | Result |
| --- | --- |
| GetCurrentReading | Most recent reading for the kind and optional device. A disconnected device returns GAMEINPUT_E_DEVICE_DISCONNECTED. A null device selects the most recent reading among connected devices. |
| GetNextReading, GetPreviousReading | Nearest reading after or before the reference. GAMEINPUT_E_REFERENCE_READING_TOO_OLD is returned when a selected device discarded a reading that could be the answer. |
| GetTemporalReading | Latest reading of the device at or before the timestamp. Future timestamps and times before the retained history return GAMEINPUT_E_TIMESTAMP_OUT_OF_RANGE. A device is required. |

A missing match returns GAMEINPUT_E_READING_NOT_FOUND. Devices from another hub return GAMEINPUT_E_DEVICE_NOT_FOUND, and interface pointers not created by this adapter return E_INVALIDARG.

## Connection and focus

On connection, the adapter publishes the status change and then a reading of the current state, even if it is neutral. On disconnection, a neutral reading is recorded if the last state was not neutral, then the status changes to zero. Held buttons are therefore released before the device disappears. Reconnecting the same slot keeps the device object and identifier, records the new state and turns vibration off until it is requested again.

The session has focus while `SxngInputSetFocus` allows it and, for the host source, the foreground window belongs to the guest process. The host source checks the foreground window with each sample and at least every 16 ms when keys are assigned.

The default focus policy delivers background controller input. With GameInputDisableBackgroundInput or GameInputExclusiveForegroundInput, losing focus records a neutral reading for each connected device whose last state was not neutral, withholds host changes and stops vibration. Regaining focus records the current host state if it differs and restores the requested vibration. The guide and share policy bits are accepted and have no effect because no system button source exists.

Identical consecutive states do not create readings. Each distinct replay state creates one. The host source may miss changes shorter than its sampling interval and detects a new controller within the rescan interval.

## Callbacks

Reading callbacks receive every matching reading in sequence order. With a positive analog threshold, a reading is delivered when the buttons change or an analog value differs from the last delivered state by more than the threshold. The first reading for each device is always delivered. Negative or non-finite thresholds are rejected.

Device callbacks are invoked when a bit selected by the status filter changes. Asynchronous enumeration queues current matching devices with previous status zero. Blocking enumeration invokes the callback on the calling thread before registration returns. Status changes that happen meanwhile are delivered after the enumeration. StopCallback ends an enumeration in progress before its next device.

Queued callbacks run on the `sxng-input` thread. One dispatch lock serializes all invocations, including blocking enumeration, and the adapter does not hold its state lock while calling guest code. Callbacks may call the adapter again. The reading and device pointers passed to a callback are valid for the call. Callers must use AddRef to keep them.

The queue holds 1024 deliveries. When it is full, the oldest queued reading delivery is discarded, and the next reading delivered to that registration reports `hasOverrunOccurred`. When only device status deliveries remain, the queued changes of one device for the same registration are merged into one continuous change, or removed if the status returned to its initial value. A hub accepts 64 registrations and returns E_OUTOFMEMORY beyond them. StopCallback prevents further invocations and removes queued deliveries. UnregisterCallback stops the registration and waits up to the timeout for an invocation on another thread to finish. It returns false for an unknown token or when the wait expires. After an expired wait, the token stays valid and a new call can confirm that the callback has ended. An invocation on the calling thread does not block unregistration.

## Vibration

SetRumbleState clamps each motor to [0, 1], treats NaN as zero and a null pointer as off, and masks motors the device does not support. An input profile scales the result. The host maps the low- and high-frequency motors to XInput left and right motor speeds scaled by 65535. Requests for a disconnected device are ignored. Output is withheld while focus suppresses input. It is cleared on disconnection and when the hub stops.

## Unsupported operations

The following operations return explicit results: dispatchers, aggregate devices, lookup by object, handle or string, OEM device support, system button and keyboard layout callbacks, force feedback and haptics, and raw device reports or I/O. These return E_NOTIMPL with null outputs and zero tokens. Exclusive raw access returns false. Controller axis, button and switch arrays and the key, touch, mouse, motion, arcade stick, flight stick, racing wheel and UI navigation views report zero or false. Fixed-size states are zero-filled. Battery state reports unknown.

## Ownership and threading

All objects are reference counted with atomic counts and freed on the final Release. Readings retain their device, and device objects retain their information block, so both remain valid after the hub stops. Rumble requests after the hub stops are ignored. The host uses one thread for sampling, one for PlayStation controllers and, when keys are assigned, one for raw input. All threads are joined when the last instance is released, except the delivery thread when the release happens inside a callback; it then exits after the callback returns. The module must stay loaded while its objects exist.

The hub lock protects devices, history, registrations and the delivery queue. Lock order is dispatch, then state. XInput sampling, raw input decoding and pointer confinement run outside the state lock. Vibration output is applied under it.

## Unsafe boundaries

- `reading::ReadingRef` owns exactly one count of an intrusive reading object. Pointers received from the guest are checked against the adapter's interface table before a count is added.
- `raw::Registration` creates and destroys its message-only window and raw input registration on the same thread. `GetRawInputData` writes at most one `RAWINPUT` structure, and the union member is selected by the reported device type.
- `hid::Transfer` keeps its buffer, event and `OVERLAPPED` structure at fixed addresses. A pending operation is cancelled and awaited before they are released. Reports are decoded only from the length that the transfer returned.
- `host::Capture` releases the pointer confinement it applied when focus is lost, when the poller ends or when the client area cannot be resolved.

## Verification

The [input kit](https://github.com/highlatency504/SXNG/tree/lab/kits/input) verifies the contract with synthetic replay, complete sessions with a synthetic guest and an optional desktop case with real keyboard and mouse events. PlayStation report formats are verified with simulated report streams. Other controllers without an XInput driver are not supported yet.
