import argparse
import ctypes as c
import math
from pathlib import Path
import shutil
import statistics
import struct
import subprocess
import tempfile
import threading
import time
import unittest
import uuid


DIRECTORY = None
PTR = c.c_void_p
U32 = c.c_uint32
U64 = c.c_uint64
F32 = c.c_float
HR = c.c_long


def hresult(value):
    return struct.unpack("<i", struct.pack("<I", value))[0]


OK = 0
NOT_IMPLEMENTED = hresult(0x80004001)
NO_INTERFACE = hresult(0x80004002)
POINTER_ERROR = hresult(0x80004003)
INVALID_ARGUMENT = hresult(0x80070057)
ILLEGAL_METHOD_CALL = hresult(0x8000000E)
DEVICE_DISCONNECTED = hresult(0x838A0001)
DEVICE_NOT_FOUND = hresult(0x838A0002)
READING_NOT_FOUND = hresult(0x838A0003)
REFERENCE_TOO_OLD = hresult(0x838A0004)
TIMESTAMP_OUT_OF_RANGE = hresult(0x838A0005)

KIND_GAMEPAD = 0x40000
KIND_KEYBOARD = 0x10
STATUS_ACTIVE = 0x7
ANY_STATUS = 0xFFFFFF
DISABLE_BACKGROUND_INPUT = 0x1
HOST, REPLAY = 0, 1
ASYNC, BLOCKING = 1, 2
HISTORY = 512
QUEUE = 1024
INFO_SIZE = 328
INFO_OFFSETS = {"deviceId": 32, "deviceFamily": 96, "supportedInput": 104, "supportedRumbleMotors": 108,
                "gamepadInfo": 256, "displayName": 296, "supportedSystemButtons": 320}
VTABLE_SLOTS = {"vtable.IGameInput": 22, "vtable.IGameInputReading": 25, "vtable.IGameInputDevice": 22,
                "slot.IGameInput.RegisterReadingCallback": 8, "slot.IGameInput.FindDeviceFromId": 16,
                "slot.IGameInput.SetFocusPolicy": 21, "slot.IGameInputReading.GetGamepadState": 22,
                "slot.IGameInputDevice.SetRumbleState": 10, "slot.IGameInputDevice.AcquireExclusiveRawDeviceAccess": 20}
XBOX_LABELS = [4, 5, 7, 8, 9, 10, 11, 12, 13, 14, 15, 18, 17, 20]

A, B, X, Y = 0x4, 0x8, 0x10, 0x20
MENU, VIEW, LEFT_SHOULDER, RIGHT_SHOULDER = 0x1, 0x2, 0x400, 0x800

GAME_INPUT_IID = uuid.UUID("11BE2A7E-4254-445A-9C09-FFC40F006918")
READING_IID = uuid.UUID("2156947A-E1FA-4DE0-A30B-D812931DBD8D")
DEVICE_IID = uuid.UUID("31DD86FB-4C1B-408A-868F-439B3CD47125")
UNKNOWN_IID = uuid.UUID("00000000-0000-0000-C000-000000000046")
FOREIGN_IID = uuid.UUID("0EC870A6-5D7E-4C22-8CFC-5BAAE07616ED")


class Gamepad(c.Structure):
    _fields_ = [("buttons", U32), ("left_trigger", F32), ("right_trigger", F32), ("left_x", F32),
                ("left_y", F32), ("right_x", F32), ("right_y", F32)]

    def values(self):
        return tuple(getattr(self, name) for name, _ in self._fields_)


class Rumble(c.Structure):
    _fields_ = [("low", F32), ("high", F32), ("left_trigger", F32), ("right_trigger", F32)]

    def values(self):
        return (self.low, self.high, self.left_trigger, self.right_trigger)


class Battery(c.Structure):
    _fields_ = [("charge_rate", F32), ("max_charge_rate", F32), ("remaining", F32), ("full", F32),
                ("status", c.c_int32)]


READING_CALLBACK = c.WINFUNCTYPE(None, U64, PTR, PTR, c.c_bool)
DEVICE_CALLBACK = c.WINFUNCTYPE(None, U64, PTR, PTR, U64, U32, U32)


def pad(buttons=0, lt=0.0, rt=0.0, lx=0.0, ly=0.0, rx=0.0, ry=0.0):
    return Gamepad(buttons, lt, rt, lx, ly, rx, ry)


def f32(value):
    return struct.unpack("<f", struct.pack("<f", value))[0]


def expected(state):
    return tuple(value if index == 0 else f32(value) for index, value in enumerate(state.values()))


def method(pointer, index, result, *arguments):
    table = c.cast(pointer, c.POINTER(c.POINTER(PTR))).contents
    function = c.WINFUNCTYPE(result, PTR, *arguments)(table[index])
    return lambda *values: function(pointer, *values)


def query(pointer, iid):
    identifier = (c.c_ubyte * 16).from_buffer_copy(iid.bytes_le)
    out = PTR()
    result = method(pointer, 0, HR, PTR, c.POINTER(PTR))(c.addressof(identifier), c.byref(out))
    return result, out.value


def release(pointer):
    return method(pointer, 2, U32)()


class Reading:
    def __init__(self, pointer):
        self.pointer = pointer

    def kind(self):
        return method(self.pointer, 3, U32)()

    def sequence(self, kind=KIND_GAMEPAD):
        return method(self.pointer, 4, U64, U32)(kind)

    def timestamp(self):
        return method(self.pointer, 5, U64)()

    def device(self):
        out = PTR()
        method(self.pointer, 6, None, c.POINTER(PTR))(c.byref(out))
        return Device(out.value)

    def gamepad(self):
        state = Gamepad()
        if not method(self.pointer, 22, c.c_bool, c.POINTER(Gamepad))(c.byref(state)):
            raise AssertionError("gamepad state is unavailable")
        return state

    def release(self):
        return release(self.pointer)


class Device:
    def __init__(self, pointer):
        self.pointer = pointer

    def info(self):
        address = method(self.pointer, 3, PTR)()
        return c.string_at(address, INFO_SIZE), address

    def status(self):
        return method(self.pointer, 4, U32)()

    def battery(self):
        state = Battery()
        method(self.pointer, 5, None, c.POINTER(Battery))(c.byref(state))
        return state

    def rumble(self, params):
        method(self.pointer, 10, None, c.POINTER(Rumble))(c.byref(params) if params is not None else None)

    def device_id(self):
        return self.info()[0][32:64]

    def release(self):
        return release(self.pointer)


class Input:
    def __init__(self, dll):
        out = PTR()
        result = dll.GameInputCreate(c.byref(out))
        if result != OK:
            raise AssertionError(f"GameInputCreate returned {result:#x}")
        self.pointer = out.value

    def timestamp(self):
        return method(self.pointer, 3, U64)()

    def current(self, kind=KIND_GAMEPAD, device=None):
        out = PTR()
        result = method(self.pointer, 4, HR, U32, PTR, c.POINTER(PTR))(
            kind, device.pointer if device else None, c.byref(out))
        return result, Reading(out.value) if out.value else None

    def adjacent(self, index, reference, kind, device):
        out = PTR()
        result = method(self.pointer, index, HR, PTR, U32, PTR, c.POINTER(PTR))(
            reference.pointer, kind, device.pointer if device else None, c.byref(out))
        return result, Reading(out.value) if out.value else None

    def next(self, reference, kind=KIND_GAMEPAD, device=None):
        return self.adjacent(5, reference, kind, device)

    def previous(self, reference, kind=KIND_GAMEPAD, device=None):
        return self.adjacent(6, reference, kind, device)

    def temporal(self, timestamp, device):
        out = PTR()
        result = method(self.pointer, 7, HR, U64, PTR, c.POINTER(PTR))(
            timestamp, device.pointer if device else None, c.byref(out))
        return result, Reading(out.value) if out.value else None

    def register_reading(self, callback, kind=KIND_GAMEPAD, threshold=0.0, device=None):
        token = U64(99)
        result = method(self.pointer, 8, HR, PTR, U32, F32, PTR, READING_CALLBACK, c.POINTER(U64))(
            device.pointer if device else None, kind, threshold, None, callback, c.byref(token))
        return result, token.value

    def register_device(self, callback, enumeration=0, status_filter=ANY_STATUS, kind=KIND_GAMEPAD):
        token = U64(99)
        result = method(self.pointer, 9, HR, PTR, U32, U32, U32, PTR, DEVICE_CALLBACK, c.POINTER(U64))(
            None, kind, status_filter, enumeration, None, callback, c.byref(token))
        return result, token.value

    def stop(self, token):
        method(self.pointer, 12, None, U64)(token)

    def unregister(self, token, timeout=1_000_000):
        return method(self.pointer, 13, c.c_bool, U64, U64)(token, timeout)

    def find(self, device_id):
        out = PTR()
        identifier = (c.c_ubyte * 32).from_buffer_copy(device_id)
        result = method(self.pointer, 16, HR, PTR, c.POINTER(PTR))(c.addressof(identifier), c.byref(out))
        return result, Device(out.value) if out.value else None

    def focus_policy(self, policy):
        method(self.pointer, 21, None, U32)(policy)

    def release(self):
        return release(self.pointer)


def bind(dll, name, result, *arguments):
    function = getattr(dll, name)
    function.restype = result
    function.argtypes = arguments
    return function


def msvc_layout(source):
    vswhere = Path(r"C:\Program Files (x86)\Microsoft Visual Studio\Installer\vswhere.exe")
    if not vswhere.exists():
        return None
    location = subprocess.run([str(vswhere), "-latest", "-products", "*", "-requires",
                               "Microsoft.VisualStudio.Component.VC.Tools.x86.x64", "-property", "installationPath"],
                              capture_output=True, text=True, check=False).stdout.strip()
    vcvars = Path(location) / "VC/Auxiliary/Build/vcvars64.bat" if location else None
    if vcvars is None or not vcvars.exists():
        return None
    with tempfile.TemporaryDirectory() as directory:
        work = Path(directory)
        shutil.copy(source, work / "probe.c")
        script = work / "build.cmd"
        script.write_text(f'@call "{vcvars}" >nul\r\n@cd /d "{work}"\r\n@cl /nologo /W3 probe.c /Fe:probe.exe\r\n',
                          encoding="ascii")
        built = subprocess.run(["cmd", "/d", "/c", str(script)], capture_output=True, text=True, check=False)
        if built.returncode != 0 or not (work / "probe.exe").exists():
            raise AssertionError(built.stdout + built.stderr)
        probed = subprocess.run([str(work / "probe.exe")], capture_output=True, text=True, check=True)
        return dict(line.split("=") for line in probed.stdout.split())


class InputCheck(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.dll = c.WinDLL(str(DIRECTORY / "gameinput.dll"))
        bind(cls.dll, "GameInputCreate", HR, c.POINTER(PTR))
        cls.select = bind(cls.dll, "SxngInputSelectSource", HR, U32)
        cls.focus = bind(cls.dll, "SxngInputSetFocus", HR, U32)
        cls.connect_raw = bind(cls.dll, "SxngInputReplayConnect", HR, U32, c.POINTER(Gamepad))
        cls.submit_raw = bind(cls.dll, "SxngInputReplaySubmit", HR, U32, c.POINTER(Gamepad))
        cls.disconnect = bind(cls.dll, "SxngInputReplayDisconnect", HR, U32)
        cls.applied_raw = bind(cls.dll, "SxngInputReplayRumble", HR, U32, c.POINTER(Rumble))
        cls.drain = bind(cls.dll, "SxngInputDrain", HR, U64)

    def setUp(self):
        self.assertEqual(self.focus(1), OK)
        self.assertEqual(self.select(REPLAY), OK)
        self.input = Input(self.dll)
        self.held = []

    def tearDown(self):
        for item in reversed(self.held):
            item.release()
        if self.input is not None:
            self.assertEqual(self.input.release(), 0)
        self.assertEqual(self.focus(1), OK)
        self.assertEqual(self.select(REPLAY), OK, "the input hub stops after its last instance")

    def keep(self, item):
        if item is not None:
            self.held.append(item)
        return item

    def connect(self, slot, state=None):
        self.assertEqual(self.connect_raw(slot, c.byref(state) if state is not None else None), OK)

    def submit(self, slot, state):
        self.assertEqual(self.submit_raw(slot, c.byref(state)), OK)

    def applied(self, slot):
        out = Rumble()
        self.assertEqual(self.applied_raw(slot, c.byref(out)), OK)
        return out.values()

    def settle(self):
        self.assertEqual(self.drain(10_000_000), OK)

    def current(self, device=None):
        result, reading = self.input.current(KIND_GAMEPAD, device)
        self.assertEqual(result, OK)
        return self.keep(reading)

    def device(self, slot=0, state=None):
        self.connect(slot, state)
        return self.keep(self.current().device())

    def test_i01_layout_identity_and_interfaces(self):
        device = self.device(0)
        data, address = device.info()
        self.assertEqual(struct.unpack_from("<I", data, 0)[0], INFO_SIZE)
        self.assertEqual(data[32:36], b"SXNG")
        self.assertEqual(data[32:64], data[64:96])
        self.assertEqual(struct.unpack_from("<iIII", data, 96), (-1, 0, KIND_GAMEPAD, 0xF))
        labels, = struct.unpack_from("<Q", data, INFO_OFFSETS["gamepadInfo"])
        self.assertEqual(list(struct.unpack("<14i", c.string_at(labels, 56))), XBOX_LABELS)
        name, = struct.unpack_from("<Q", data, INFO_OFFSETS["displayName"])
        size, points, text = struct.unpack("<IIQ", c.string_at(name, 16))
        self.assertEqual((size, points, c.string_at(text)), (9, 9, b"Gamepad 1"))
        self.assertEqual(struct.unpack_from("<I", data, INFO_OFFSETS["supportedSystemButtons"])[0], 0)
        self.assertEqual(device.info()[1], address)
        self.assertNotEqual(self.device(1).device_id(), device.device_id())
        for pointer, accepted in ((self.input.pointer, GAME_INPUT_IID), (device.pointer, DEVICE_IID),
                                  (self.current().pointer, READING_IID)):
            for iid in (accepted, UNKNOWN_IID):
                result, out = query(pointer, iid)
                self.assertEqual((result, out), (OK, pointer))
                release(out)
            self.assertEqual(query(pointer, FOREIGN_IID), (NO_INTERFACE, None))

    def test_i02_layout_matches_public_header(self):
        layout = msvc_layout(Path(__file__).with_name("layout_probe.c"))
        if layout is None:
            self.skipTest("MSVC is unavailable; the adapter keeps compile-time layout assertions")
        self.assertEqual(int(layout["GameInputDeviceInfo"]), INFO_SIZE)
        for field, offset in INFO_OFFSETS.items():
            self.assertEqual(int(layout[field]), offset, field)
        self.assertEqual(int(layout["GameInputGamepadState"]), c.sizeof(Gamepad))
        self.assertEqual(int(layout["GameInputRumbleParams"]), c.sizeof(Rumble))
        self.assertEqual(int(layout["GameInputBatteryState"]), c.sizeof(Battery))
        for key, slot in VTABLE_SLOTS.items():
            self.assertEqual(int(layout[key]), slot, key)

    def test_i03_source_and_replay_validation(self):
        self.assertEqual(self.select(HOST), ILLEGAL_METHOD_CALL)
        self.assertEqual(self.select(7), INVALID_ARGUMENT)
        self.assertEqual(self.connect_raw(8, None), INVALID_ARGUMENT)
        self.assertEqual(self.submit_raw(0, c.byref(pad())), DEVICE_DISCONNECTED)
        self.assertEqual(self.disconnect(0), DEVICE_DISCONNECTED)
        self.connect(0)
        self.assertEqual(self.submit_raw(0, None), POINTER_ERROR)
        for invalid in (pad(lt=1.5), pad(rt=-0.1), pad(lx=math.nan), pad(ry=-1.01), pad(buttons=0x4000)):
            self.assertEqual(self.submit_raw(0, c.byref(invalid)), INVALID_ARGUMENT)
        self.assertEqual(self.applied_raw(0, None), POINTER_ERROR)
        self.assertEqual(self.input.current(KIND_KEYBOARD)[0], READING_NOT_FOUND)

    def test_i04_disconnect_and_reconnect_preserve_controls(self):
        events = []
        callback = DEVICE_CALLBACK(lambda token, context, device, timestamp, current, previous:
                                   events.append((current, previous)))
        result, token = self.input.register_device(callback)
        self.assertEqual(result, OK)
        first = pad(A | LEFT_SHOULDER, rt=0.75, lx=0.5, ly=-0.25)
        second = pad(A | Y, lt=0.125, rx=-0.5, ry=1.0)
        third = pad(B | X | MENU, lt=1.0, lx=-1.0, ry=0.333)
        self.connect(0, first)
        reading = self.current()
        device = self.keep(reading.device())
        identity = device.device_id()
        self.assertEqual(reading.gamepad().values(), expected(first))
        self.assertEqual(device.status(), STATUS_ACTIVE)
        self.submit(0, second)
        self.assertEqual(self.disconnect(0), OK)
        self.assertEqual(device.status(), 0)
        self.assertEqual(self.input.current(KIND_GAMEPAD, device)[0], DEVICE_DISCONNECTED)
        self.assertEqual(self.current().gamepad().values(), expected(pad()))
        self.connect(0, third)
        self.assertEqual(device.status(), STATUS_ACTIVE)
        result, found = self.input.find(identity)
        self.keep(found)
        self.assertEqual((result, found.pointer), (OK, device.pointer))
        self.assertEqual(self.current(device).gamepad().values(), expected(third))
        history = [reading.gamepad().values()]
        cursor = reading
        while True:
            result, following = self.input.next(cursor, KIND_GAMEPAD, device)
            if result == READING_NOT_FOUND:
                break
            self.assertEqual(result, OK)
            cursor = self.keep(following)
            history.append(cursor.gamepad().values())
        self.assertEqual(history, [expected(first), expected(second), expected(pad()), expected(third)])
        self.settle()
        self.assertEqual(events, [(STATUS_ACTIVE, 0), (0, STATUS_ACTIVE), (STATUS_ACTIVE, 0)])
        self.assertTrue(self.input.unregister(token))

    def test_i05_focus_loss_has_defined_results(self):
        device = self.device(0)
        held = pad(A, rt=1.0, lx=0.5)
        self.submit(0, held)
        before = self.current().sequence()
        self.assertEqual(self.focus(0), OK)
        self.assertEqual(self.current().sequence(), before, "the default policy keeps background input")
        self.input.focus_policy(DISABLE_BACKGROUND_INPUT)
        neutral = self.current()
        self.assertEqual((neutral.sequence(), neutral.gamepad().values()), (before + 1, expected(pad())))
        device.rumble(Rumble(0.5, 0.25, 0.0, 0.0))
        self.assertEqual(self.applied(0), (0.0, 0.0, 0.0, 0.0))
        later = pad(B, ly=-1.0)
        for state in (later, held, later):
            self.submit(0, state)
        self.assertEqual(self.current().sequence(), before + 1, "background input is withheld")
        self.assertEqual(self.focus(1), OK)
        restored = self.current()
        self.assertEqual((restored.sequence(), restored.gamepad().values()), (before + 2, expected(later)))
        self.assertEqual(self.applied(0), (0.5, 0.25, 0.0, 0.0))

    def test_i06_repetition_coalesces_identical_states(self):
        delivered = []

        def on_reading(token, context, pointer, overrun):
            reading = Reading(pointer)
            delivered.append((reading.sequence(), reading.gamepad().buttons))

        callback = READING_CALLBACK(on_reading)
        self.connect(0)
        result, token = self.input.register_reading(callback)
        self.assertEqual(result, OK)
        start = self.current().sequence()
        for _ in range(5):
            self.submit(0, pad(A))
        self.assertEqual(self.current().sequence(), start + 1)
        for _ in range(100):
            self.submit(0, pad())
            self.submit(0, pad(A))
        self.settle()
        self.assertEqual([sequence for sequence, _ in delivered], list(range(start + 1, start + 202)))
        self.assertEqual([buttons for _, buttons in delivered], [A] + [0, A] * 100)
        self.assertTrue(self.input.unregister(token))

    def test_i07_simultaneous_devices_and_buttons(self):
        delivered = []

        def on_reading(token, context, pointer, overrun):
            reading = Reading(pointer)
            device = reading.device()
            slot = device.device_id()[5]
            device.release()
            delivered.append((reading.sequence(), reading.timestamp(), slot, reading.gamepad().left_x))

        callback = READING_CALLBACK(on_reading)
        devices = [self.device(slot) for slot in range(4)]
        result, token = self.input.register_reading(callback)
        self.assertEqual(result, OK)
        count = 250
        states = [[pad(A if index % 2 else B, lx=(index + 1) / count * (1 if slot % 2 else -1))
                   for index in range(count)] for slot in range(4)]
        barrier = threading.Barrier(4)
        failures = []

        def submitter(slot):
            barrier.wait()
            for state in states[slot]:
                outcome = self.submit_raw(slot, c.byref(state))
                if outcome != OK:
                    failures.append((slot, outcome))

        threads = [threading.Thread(target=submitter, args=(slot,)) for slot in range(4)]
        for thread in threads:
            thread.start()
        for thread in threads:
            thread.join()
        self.settle()
        self.assertEqual(failures, [])
        self.assertEqual(len(delivered), 4 * count)
        sequences = [entry[0] for entry in delivered]
        self.assertEqual(sequences, sorted(set(sequences)))
        timestamps = [entry[1] for entry in delivered]
        self.assertEqual(timestamps, sorted(timestamps))
        for slot in range(4):
            self.assertEqual([entry[3] for entry in delivered if entry[2] == slot],
                             [f32(state.left_x) for state in states[slot]])
            self.assertEqual(self.current(devices[slot]).gamepad().values(), expected(states[slot][-1]))
        self.assertEqual(self.current().sequence(), max(sequences))
        chord = pad(A | B | X | Y | LEFT_SHOULDER | RIGHT_SHOULDER | MENU | VIEW, lt=0.5, rt=0.5)
        self.submit(0, chord)
        self.assertEqual(self.current(devices[0]).gamepad().values(), expected(chord))
        self.assertTrue(self.input.unregister(token))

    def test_i08_replay_latency_and_event_delivery(self):
        received = []
        overruns = []

        def on_reading(token, context, pointer, overrun):
            reading = Reading(pointer)
            received.append((reading.sequence(), reading.timestamp(), self.input.timestamp(),
                             reading.gamepad().left_y))
            if overrun:
                overruns.append(token)

        callback = READING_CALLBACK(on_reading)
        self.connect(0)
        result, token = self.input.register_reading(callback)
        self.assertEqual(result, OK)

        def replay(count, period):
            start = self.current().sequence()
            first = len(received)
            submitted = []
            immediate = 0
            began = time.perf_counter()
            for index in range(count):
                if period:
                    time.sleep(max(0.0, began + index * period - time.perf_counter()))
                state = pad(A if index % 3 == 0 else 0, ly=((index % 200) - 100) / 100.0, rt=(index % 7) / 7.0)
                submitted.append(f32(state.left_y))
                self.submit(0, state)
                immediate += self.current().sequence() == start + index + 1
            elapsed = time.perf_counter() - began
            self.settle()
            batch = received[first:]
            self.assertEqual(immediate, count, "a submitted state is current when the call returns")
            self.assertEqual([entry[0] for entry in batch], list(range(start + 1, start + count + 1)))
            self.assertEqual([entry[3] for entry in batch], submitted)
            latency = sorted(entry[2] - entry[1] for entry in batch)
            self.assertGreaterEqual(latency[0], 0)
            return elapsed, latency

        def percentile(latency, value):
            return latency[min(len(latency) - 1, int(len(latency) * value))]

        burst, queued = replay(2000, 0)
        paced, latency = replay(1000, 0.001)
        self.assertEqual(overruns, [])
        print(f"\nI08 burst: 2000 readings in {burst * 1000:.1f} ms, queued delivery us "
              f"p50={percentile(queued, 0.5)} max={queued[-1]}", flush=True)
        print(f"I08 paced 1 kHz: 1000 readings in {paced * 1000:.1f} ms, delivery latency us "
              f"p50={percentile(latency, 0.5)} p95={percentile(latency, 0.95)} p99={percentile(latency, 0.99)} "
              f"max={latency[-1]} mean={statistics.mean(latency):.1f}", flush=True)
        self.assertLess(percentile(latency, 0.99), 20_000)
        self.assertTrue(self.input.unregister(token))

    def test_i09_history_navigation_and_time(self):
        device = self.device(0)
        first = self.current()
        for index in range(HISTORY + 20):
            self.submit(0, pad(lx=(index % 50) / 50.0 + 0.01))
        self.assertEqual(self.input.next(first)[0], REFERENCE_TOO_OLD)
        self.assertEqual(self.input.previous(first)[0], REFERENCE_TOO_OLD)
        latest = self.current(device)
        result, previous = self.input.previous(latest, KIND_GAMEPAD, device)
        self.keep(previous)
        self.assertEqual((result, previous.sequence()), (OK, latest.sequence() - 1))
        self.assertEqual(self.input.next(latest)[0], READING_NOT_FOUND)
        result, temporal = self.input.temporal(self.input.timestamp(), device)
        self.keep(temporal)
        self.assertEqual((result, temporal.sequence()), (OK, latest.sequence()))
        result, temporal = self.input.temporal(previous.timestamp(), device)
        self.keep(temporal)
        self.assertEqual(result, OK)
        self.assertLessEqual(temporal.timestamp(), previous.timestamp())
        self.assertGreaterEqual(temporal.sequence(), previous.sequence())
        self.assertEqual(self.input.temporal(self.input.timestamp() + 10_000_000, device)[0], TIMESTAMP_OUT_OF_RANGE)
        self.assertEqual(self.input.temporal(1, device)[0], TIMESTAMP_OUT_OF_RANGE)
        self.assertEqual(self.input.temporal(self.input.timestamp(), None)[0], INVALID_ARGUMENT)
        self.assertEqual(self.input.find(b"\x00" * 32)[0], DEVICE_NOT_FOUND)

    def test_i10_callback_threshold_stop_unregister_and_enumeration(self):
        filtered = []
        callback = READING_CALLBACK(lambda token, context, pointer, overrun:
                                    filtered.append(round(Reading(pointer).gamepad().left_x, 3)))
        self.connect(0)
        result, token = self.input.register_reading(callback, threshold=0.25)
        self.assertEqual(result, OK)
        self.assertGreater(token, 0)
        for value in (0.1, 0.2, 0.3, 0.4):
            self.submit(0, pad(lx=value))
        self.submit(0, pad(A, lx=0.4))
        self.settle()
        self.assertEqual(filtered, [0.1, 0.4, 0.4])
        self.input.stop(token)
        self.submit(0, pad(B))
        self.settle()
        self.assertEqual(len(filtered), 3)
        self.assertTrue(self.input.unregister(token))
        self.assertFalse(self.input.unregister(token))
        self.assertEqual(self.input.register_reading(READING_CALLBACK(), threshold=0.0), (INVALID_ARGUMENT, 0))
        self.assertEqual(self.input.register_reading(callback, threshold=-1.0), (INVALID_ARGUMENT, 0))

        enumerated = []
        returned = []
        blocking = DEVICE_CALLBACK(lambda token, context, device, timestamp, current, previous:
                                   enumerated.append((len(returned), current, previous)))
        self.connect(1)
        result, blocking_token = self.input.register_device(blocking, BLOCKING, STATUS_ACTIVE)
        returned.append(True)
        self.assertEqual(result, OK)
        self.assertEqual(enumerated, [(0, STATUS_ACTIVE, 0), (0, STATUS_ACTIVE, 0)])
        asynchronous = []
        later = DEVICE_CALLBACK(lambda token, context, device, timestamp, current, previous:
                                asynchronous.append(current))
        result, async_token = self.input.register_device(later, ASYNC, STATUS_ACTIVE)
        self.assertEqual(result, OK)
        self.settle()
        self.assertEqual(asynchronous, [STATUS_ACTIVE, STATUS_ACTIVE])

        inner = []
        holder = {}
        reentrant = READING_CALLBACK(lambda token, context, pointer, overrun:
                                     inner.append(self.input.unregister(holder["token"], 0)))
        result, holder["token"] = self.input.register_reading(reentrant)
        self.assertEqual(result, OK)
        self.submit(0, pad(Y))
        self.submit(0, pad(X))
        self.settle()
        self.assertEqual(inner, [True])
        for issued in (blocking_token, async_token):
            self.assertTrue(self.input.unregister(issued))

    def test_i11_bounded_queue_reports_overrun(self):
        gate = threading.Event()
        seen = []

        def on_reading(token, context, pointer, overrun):
            gate.wait(10)
            seen.append((Reading(pointer).sequence(), bool(overrun)))

        callback = READING_CALLBACK(on_reading)
        self.connect(0)
        result, token = self.input.register_reading(callback)
        self.assertEqual(result, OK)
        submitted = QUEUE + 176
        for index in range(submitted):
            self.submit(0, pad(lx=(index % 100) / 100.0 + 0.001))
        gate.set()
        self.settle()
        sequences = [sequence for sequence, _ in seen]
        self.assertEqual(sequences, sorted(sequences))
        self.assertLess(len(seen), submitted)
        self.assertEqual(sum(flag for _, flag in seen), 1)
        self.assertEqual(sequences[-1], self.current().sequence())
        self.assertTrue(self.input.unregister(token))

    def test_i12_vibration(self):
        device = self.device(0)
        device.rumble(Rumble(0.5, 2.0, -1.0, math.nan))
        self.assertEqual(self.applied(0), (0.5, 1.0, 0.0, 0.0))
        device.rumble(Rumble(0.0, 0.0, 0.75, 0.25))
        self.assertEqual(self.applied(0), (0.0, 0.0, 0.75, 0.25))
        device.rumble(None)
        self.assertEqual(self.applied(0), (0.0, 0.0, 0.0, 0.0))
        device.rumble(Rumble(1.0, 1.0, 1.0, 1.0))
        self.assertEqual(self.disconnect(0), OK)
        self.assertEqual(self.applied(0), (0.0, 0.0, 0.0, 0.0))
        device.rumble(Rumble(1.0, 1.0, 1.0, 1.0))
        self.assertEqual(self.applied(0), (0.0, 0.0, 0.0, 0.0))
        self.connect(0)
        self.assertEqual(self.applied(0), (0.0, 0.0, 0.0, 0.0))
        self.assertEqual(device.battery().status, -1)

    def test_i13_unsupported_operations_are_explicit(self):
        device = self.device(0)
        reading = self.current()
        out = PTR(1)
        self.assertEqual(method(self.input.pointer, 14, HR, c.POINTER(PTR))(c.byref(out)), NOT_IMPLEMENTED)
        self.assertIsNone(out.value)
        token = U64(5)
        self.assertEqual(method(self.input.pointer, 10, HR, PTR, U32, PTR, PTR, c.POINTER(U64))(
            None, 1, None, None, c.byref(token)), NOT_IMPLEMENTED)
        self.assertEqual(token.value, 0)
        out = PTR(1)
        self.assertEqual(method(device.pointer, 6, HR, U32, PTR, c.POINTER(PTR))(0, None, c.byref(out)),
                         NOT_IMPLEMENTED)
        self.assertIsNone(out.value)
        self.assertFalse(method(device.pointer, 20, c.c_bool, U64)(0))
        mouse = (c.c_ubyte * 40)(*([0xAA] * 40))
        self.assertFalse(method(reading.pointer, 16, c.c_bool, PTR)(c.addressof(mouse)))
        self.assertEqual(bytes(mouse), b"\x00" * 40)
        self.assertEqual(method(reading.pointer, 8, U32)(), 0)
        self.assertEqual(reading.kind(), KIND_GAMEPAD)
        self.assertEqual(reading.sequence(KIND_KEYBOARD), 0)

    def test_i14_objects_outlive_the_last_instance(self):
        self.connect(0, pad(X, lt=0.5))
        reading = self.current()
        device = reading.device()
        self.assertEqual(self.input.release(), 0)
        self.input = None
        self.assertEqual(self.select(REPLAY), OK)
        self.assertEqual(reading.gamepad().values(), expected(pad(X, lt=0.5)))
        self.assertEqual(device.info()[0][32:36], b"SXNG")
        device.rumble(Rumble(1.0, 1.0, 0.0, 0.0))
        self.assertEqual(device.release(), 1)

    def test_i15_host_source_lifecycle(self):
        self.assertEqual(self.input.release(), 0)
        self.assertEqual(self.select(HOST), OK)
        self.input = Input(self.dll)
        first = self.input.timestamp()
        result, reading = self.input.current()
        self.keep(reading)
        self.assertIn(result, (OK, READING_NOT_FOUND))
        self.assertEqual(self.connect_raw(0, None), ILLEGAL_METHOD_CALL)
        self.assertEqual(self.drain(1_000_000), OK)
        self.assertGreaterEqual(self.input.timestamp(), first)


def main():
    global DIRECTORY
    parser = argparse.ArgumentParser(description="Verify the gamepad input adapter with synthetic replay")
    parser.add_argument("directory", type=Path, help="Engine output directory containing gameinput.dll")
    arguments, remaining = parser.parse_known_args()
    DIRECTORY = arguments.directory.resolve()
    unittest.main(argv=[__file__, "-v", *remaining])


if __name__ == "__main__":
    main()
