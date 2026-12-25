import argparse
import ctypes as c
import gc
import json
import math
from multiprocessing.connection import Listener
import os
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
import zlib


DIRECTORY = None
PTR = c.c_void_p
U32 = c.c_uint32
U64 = c.c_uint64
F32 = c.c_float
HR = c.c_long


def hresult(value):
    return struct.unpack("<i", struct.pack("<I", value))[0]


OK = 0
OUT_OF_MEMORY = hresult(0x8007000E)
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
REGISTRATIONS = 64
REPLAY_SLOTS = 8
PROFILE_VARIABLE = "SXNG_INPUT_PROFILE"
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
UP, DOWN, LEFT_THUMB, RIGHT_THUMB = 0x40, 0x80, 0x1000, 0x2000
LEFT, RIGHT = 0x100, 0x200
HAT = [UP, UP | RIGHT, RIGHT, RIGHT | DOWN, DOWN, DOWN | LEFT, LEFT, LEFT | UP]
SONY, DUALSHOCK4, DUALSHOCK4_ADAPTER, DUALSENSE = 0x054C, 0x09CC, 0x0BA0, 0x0CE6
KEY_UP, KEY_EXTENDED, KEY_E1 = 0x1, 0x2, 0x4
LEFT_DOWN, LEFT_UP, RIGHT_DOWN, RIGHT_UP, MIDDLE_DOWN, MIDDLE_UP, WHEEL = 0x1, 0x2, 0x4, 0x8, 0x10, 0x20, 0x400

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


class Mouse(c.Structure):
    _fields_ = [("flags", U32), ("data", c.c_int32), ("dx", c.c_int32), ("dy", c.c_int32)]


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


class ReportPipe:
    def __init__(self, check, product, input_bytes, output_bytes):
        self.path = rf"\\.\pipe\sxng-input-{uuid.uuid4()}"
        self.input_bytes, self.output_bytes = input_bytes, output_bytes
        listener = Listener(self.path, "AF_PIPE")
        check.assertEqual(check.device_raw(self.path, SONY, product, input_bytes, output_bytes), OK)
        self.connection = listener.accept()
        listener.close()

    def send(self, report):
        self.connection.send_bytes(bytes(report).ljust(self.input_bytes, b"\0"))

    def receive(self, timeout=5):
        if not self.connection.poll(timeout):
            return None
        report = self.connection.recv_bytes()
        if len(report) != self.output_bytes:
            raise AssertionError(f"output report has {len(report)} bytes")
        return report

    def close(self):
        self.connection.close()


def extended(sticks=(128, 128, 128, 128), triggers=(0, 0), face=8, shoulders=0):
    return bytes((*sticks, *triggers, 0x5A, face, shoulders, 0xFF, 0))


def compact(sticks=(128, 128, 128, 128), triggers=(0, 0), face=8, shoulders=0):
    return bytes((*sticks, face, shoulders, 0xFF, *triggers))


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
        cls.key_raw = bind(cls.dll, "SxngInputReplayKey", HR, U32, U32, U32)
        cls.device_raw = bind(cls.dll, "SxngInputReplayDevice", HR, c.c_wchar_p, U32, U32, U32, U32)
        cls.mouse_raw = bind(cls.dll, "SxngInputReplayMouse", HR, c.POINTER(Mouse), U64)

    def setUp(self):
        os.environ.pop(PROFILE_VARIABLE, None)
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
        self.assertEqual(self.input.current()[0], READING_NOT_FOUND, "a disconnected device has no current reading")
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
                if not period and (index + 1) % QUEUE == 0:
                    self.settle()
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
        print(f"\nI08 batched burst: 2000 readings in {burst * 1000:.1f} ms, queued delivery us "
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


    def test_i16_readings_have_one_identity(self):
        device = self.device(0, pad(A))
        delivered = []
        callback = READING_CALLBACK(lambda token, context, pointer, overrun: delivered.append(pointer))
        result, token = self.input.register_reading(callback)
        self.assertEqual(result, OK)
        first = self.current()
        self.submit(0, pad(B))
        self.settle()
        second = self.current()
        pointers = {self.current().pointer, self.current(device).pointer, delivered[0]}
        for lookup in (self.input.next(first), self.input.temporal(self.input.timestamp(), device)):
            self.assertEqual(lookup[0], OK)
            pointers.add(self.keep(lookup[1]).pointer)
        self.assertEqual(pointers, {second.pointer})
        result, previous = self.input.previous(second)
        self.keep(previous)
        self.assertEqual((result, previous.pointer), (OK, first.pointer))
        self.assertTrue(self.input.unregister(token))

    def test_i17_quiet_devices_keep_their_readings(self):
        quiet = self.device(0, pad(X, lx=0.5))
        held = self.current(quiet)
        busy = self.device(1)
        for index in range(HISTORY + 8):
            self.submit(1, pad(lx=(index % 50) / 50.0 + 0.01))
        self.assertEqual(self.current(quiet).pointer, held.pointer)
        self.assertEqual(self.input.next(held, KIND_GAMEPAD, quiet)[0], READING_NOT_FOUND)
        result, temporal = self.input.temporal(self.input.timestamp(), quiet)
        self.keep(temporal)
        self.assertEqual((result, temporal.pointer), (OK, held.pointer))
        self.assertEqual(self.input.next(held)[0], REFERENCE_TOO_OLD, "readings of the busy device were discarded")
        self.assertEqual(self.current().pointer, self.current(busy).pointer)
        self.assertEqual(self.disconnect(1), OK)
        self.assertEqual(self.current().pointer, held.pointer)

    def test_i18_stop_during_blocking_enumeration(self):
        for slot in range(3):
            self.connect(slot)
        seen = []

        def on_device(token, context, device, timestamp, current, previous):
            seen.append(device)
            self.input.stop(token)

        callback = DEVICE_CALLBACK(on_device)
        result, token = self.input.register_device(callback, BLOCKING, STATUS_ACTIVE)
        self.assertEqual((result, len(seen)), (OK, 1))
        self.assertTrue(self.input.unregister(token))

    def test_i19_unregister_confirms_retirement_after_a_timeout(self):
        entered, gate = threading.Event(), threading.Event()
        calls = []

        def on_reading(token, context, pointer, overrun):
            calls.append(token)
            entered.set()
            gate.wait(10)

        callback = READING_CALLBACK(on_reading)
        self.connect(0)
        result, token = self.input.register_reading(callback)
        self.assertEqual(result, OK)
        self.submit(0, pad(A))
        self.assertTrue(entered.wait(5))
        self.assertFalse(self.input.unregister(token, 1000))
        self.submit(0, pad(B))
        self.assertFalse(self.input.unregister(token, 0))
        gate.set()
        self.assertTrue(self.input.unregister(token))
        self.assertFalse(self.input.unregister(token))
        self.submit(0, pad(X))
        self.settle()
        self.assertEqual(len(calls), 1)

    def test_i20_live_events_wait_for_blocking_enumeration(self):
        self.connect(0)
        self.connect(1)
        events = []
        started = threading.Event()

        def on_device(token, context, device, timestamp, current, previous):
            if not events:
                worker = threading.Thread(target=lambda: (self.disconnect(1), started.set()))
                worker.start()
                started.wait(5)
                worker.join()
                time.sleep(0.05)
            events.append((Device(device).device_id()[5], current, previous))

        callback = DEVICE_CALLBACK(on_device)
        result, token = self.input.register_device(callback, BLOCKING)
        self.assertEqual(result, OK)
        self.settle()
        self.assertEqual(events, [(0, STATUS_ACTIVE, 0), (1, STATUS_ACTIVE, 0), (1, 0, STATUS_ACTIVE)])
        self.assertTrue(self.input.unregister(token))

    def test_i21_registrations_and_status_queue_are_bounded(self):
        gate, entered = threading.Event(), threading.Event()
        events = []

        def on_device(token, context, device, timestamp, current, previous):
            entered.set()
            gate.wait(20)
            events.append((current, previous))

        callback = DEVICE_CALLBACK(on_device)
        tokens = []
        for _ in range(REGISTRATIONS):
            result, token = self.input.register_device(callback)
            self.assertEqual(result, OK)
            tokens.append(token)
        self.assertEqual(self.input.register_device(callback), (OUT_OF_MEMORY, 0))
        self.assertEqual(self.input.register_reading(READING_CALLBACK(lambda *values: None)), (OUT_OF_MEMORY, 0))
        for token in tokens[1:]:
            self.assertTrue(self.input.unregister(token))
        self.connect(0)
        self.assertTrue(entered.wait(5))
        for _ in range(QUEUE * 2):
            self.assertEqual(self.disconnect(0), OK)
            self.connect(0)
        gate.set()
        self.settle()
        self.assertLessEqual(len(events), QUEUE + REPLAY_SLOTS)
        self.assertEqual(events[-1][0], STATUS_ACTIVE)
        for before, after in zip(events, events[1:]):
            self.assertEqual(after[1], before[0], "status transitions stay continuous")
        self.assertTrue(self.input.unregister(tokens[0]))

    def test_i22_last_release_inside_callbacks(self):
        for enumeration in (BLOCKING, ASYNC):
            with self.subTest(enumeration=enumeration):
                self.connect(0)
                self.connect(1)
                done = threading.Event()
                calls = []

                def on_device(token, context, device, timestamp, current, previous):
                    calls.append(self.input.release())
                    done.set()

                callback = DEVICE_CALLBACK(on_device)
                result, _ = self.input.register_device(callback, enumeration, STATUS_ACTIVE)
                self.assertEqual(result, OK)
                self.assertTrue(done.wait(5))
                time.sleep(0.05)
                self.assertEqual(calls, [0])
                self.assertEqual(self.select(REPLAY), OK, "the hub stops with the last instance")
                self.input = Input(self.dll)

    def restart(self, profile):
        for item in reversed(self.held):
            item.release()
        self.held.clear()
        self.assertEqual(self.input.release(), 0)
        os.environ[PROFILE_VARIABLE] = json.dumps(profile)
        self.input = Input(self.dll)

    def key(self, scan, down=True, extended=False, virtual_key=0):
        flags = (0 if down else KEY_UP) | (KEY_EXTENDED if extended else 0)
        self.assertEqual(self.key_raw(scan, flags, virtual_key), OK)

    def mouse(self, flags=0, data=0, dx=0, dy=0, elapsed=0):
        self.assertEqual(self.mouse_raw(c.byref(Mouse(flags, data, dx, dy)), elapsed), OK)

    def state(self):
        return self.current().gamepad()

    def close(self, actual, *wanted):
        for value, target in zip(actual, wanted, strict=True):
            self.assertAlmostEqual(value, target, places=5)

    def test_p01_buttons_follow_the_profile(self):
        self.restart({"buttons": {"a": "b", "b": "a", "x": None, "leftBumper": "leftTrigger",
                                  "leftTrigger": "y", "menu": "up"}})
        self.connect(0, pad(A | X | UP))
        self.assertEqual(self.state().buttons, B | UP | MENU)
        self.submit(0, pad(B | Y, lt=0.49))
        state = self.state()
        self.assertEqual((state.buttons, state.left_trigger), (A | Y, 1.0))
        self.submit(0, pad(lt=0.5))
        state = self.state()
        self.assertEqual((state.buttons, state.left_trigger), (LEFT_SHOULDER, 0.0))

    def test_p02_sticks_and_triggers_follow_their_curves(self):
        stick = {"deadZone": 20, "outerZone": 80, "curve": "linear", "invertX": True, "invertY": False}
        self.restart({"leftStick": stick, "rightStick": {"deadZone": 0, "outerZone": 100, "curve": "precise"},
                      "leftTrigger": {"start": 20, "end": 70}})
        self.connect(0, pad(lx=0.2, ry=0.5, lt=0.2, rt=0.3))
        state = self.state()
        self.close(state.values()[1:], 0.0, 0.3, 0.0, 0.0, 0.0, 0.5 ** 1.8)
        self.submit(0, pad(lx=0.3, ly=0.4, lt=0.45))
        state = self.state()
        self.close((state.left_x, state.left_y, state.left_trigger), -0.3, 0.4, 0.5)
        self.submit(0, pad(lx=1.0, ly=-1.0, lt=1.0))
        state = self.state()
        self.close((state.left_x, state.left_y, state.left_trigger), -math.sqrt(0.5), -math.sqrt(0.5), 1.0)
        self.restart({"swapSticks": True, "leftStick": {"invertY": True}})
        self.connect(0, pad(lx=0.25, ry=0.75))
        state = self.state()
        self.close(state.values()[3:], 0.0, -0.75, 0.25, 0.0)

    def test_p03_vibration_strength(self):
        self.restart({"vibration": {"grips": 50, "triggers": 0}})
        device = self.device(0)
        device.rumble(Rumble(1.0, 0.5, 1.0, 1.0))
        self.assertEqual(self.applied(0), (0.5, 0.25, 0.0, 0.0))

    def test_p04_keyboard_drives_the_first_controller(self):
        self.restart({"keys": {"a": "Space", "up": "ArrowUp", "rightTrigger": "Numpad8", "menu": "Pause",
                               "view": "NumLock", "moveUp": "KeyW", "moveDown": "KeyS", "moveLeft": "KeyA",
                               "moveRight": "KeyD", "b": "Lang5"}})
        device = self.keep(self.current().device())
        self.assertEqual((device.status(), device.device_id()[5]), (STATUS_ACTIVE, 0))
        self.key(0x39)
        self.key(0x39)
        self.assertEqual(self.state().buttons, A)
        self.key(0x48, extended=True)
        self.assertEqual((self.state().buttons, self.state().right_trigger), (A | UP, 0.0))
        self.key(0x48)
        self.assertEqual(self.state().right_trigger, 1.0)
        self.assertEqual(self.key_raw(0x1D, KEY_E1, 0x13), OK)
        self.assertEqual(self.key_raw(0x45, 0, 0xFF), OK)
        self.assertEqual(self.state().buttons, A | UP | MENU)
        self.key(0x45, virtual_key=0x90)
        self.assertEqual(self.state().buttons, A | UP | MENU | VIEW)
        for scan, down in ((0x39, False), (0x11, True), (0x20, True)):
            self.key(scan, down)
        state = self.state()
        self.close((state.left_x, state.left_y), math.sqrt(0.5), math.sqrt(0.5))
        self.key(0x1E)
        self.close((self.state().left_x, self.state().left_y), 0.0, 1.0)
        before = self.current().sequence()
        self.key(0x10)
        self.assertEqual(self.current().sequence(), before, "an unassigned key has no effect")

    def test_p05_mouse_steers_the_right_stick(self):
        profile = {"keys": {"rightTrigger": "Mouse0", "leftTrigger": "Mouse2", "y": "Mouse1", "up": "WheelUp",
                            "down": "WheelDown"}, "mouse": {"sensitivity": 100, "invertY": False}}
        self.restart(profile)
        for _ in range(20):
            self.mouse(dx=10, elapsed=2000)
        self.close((self.state().right_x,), 0.0)
        self.mouse(flags=LEFT_DOWN)
        self.assertEqual(self.state().right_trigger, 1.0)
        for _ in range(100):
            self.mouse(dx=2, dy=-1, elapsed=2000)
        state = self.state()
        self.assertAlmostEqual(state.right_x, 0.5, places=2)
        self.assertAlmostEqual(state.right_y, 0.25, places=2)
        for _ in range(100):
            self.mouse(dx=50, elapsed=2000)
        self.close((self.state().right_x, self.state().right_y), 1.0, 0.0)
        for _ in range(100):
            self.mouse(elapsed=2000)
        self.assertEqual((self.state().right_x, self.state().right_y), (0.0, 0.0))
        self.mouse(flags=LEFT_UP | RIGHT_DOWN | MIDDLE_DOWN)
        state = self.state()
        self.assertEqual((state.left_trigger, state.right_trigger, state.buttons), (1.0, 0.0, Y))
        self.mouse(flags=RIGHT_UP | MIDDLE_UP)
        presses = 0
        pressed = False
        self.mouse(flags=WHEEL, data=240)
        for _ in range(200):
            current = bool(self.state().buttons & UP)
            presses += current and not pressed
            pressed = current
            self.mouse(elapsed=1000)
        self.assertEqual((presses, pressed), (2, False))
        self.mouse(flags=WHEEL, data=-60)
        self.assertEqual(self.state().buttons, 0)
        self.mouse(flags=WHEEL, data=-60)
        self.assertEqual(self.state().buttons, DOWN)
        profile["mouse"] = {"sensitivity": 200, "invertY": True}
        self.restart(profile)
        self.mouse(flags=LEFT_DOWN)
        for _ in range(100):
            self.mouse(dy=-1, elapsed=2000)
        self.assertAlmostEqual(self.state().right_y, -0.5, places=2)

    def test_p06_controller_and_keyboard_combine(self):
        self.restart({"keys": {"a": "Space", "moveUp": "KeyW", "moveLeft": "KeyA"}})
        device = self.keep(self.current().device())
        self.connect(0, pad(B, lx=0.5))
        self.key(0x39)
        state = self.state()
        self.assertEqual((state.buttons, state.left_x), (A | B, 0.5))
        self.key(0x11)
        self.close((self.state().left_x, self.state().left_y), 0.0, 1.0)
        device.rumble(Rumble(1.0, 1.0, 0.0, 0.0))
        self.assertEqual(self.applied(0), (1.0, 1.0, 0.0, 0.0))
        self.assertEqual(self.disconnect(0), OK)
        self.assertEqual(device.status(), STATUS_ACTIVE, "the keyboard keeps the device connected")
        self.assertEqual((self.state().buttons, self.applied(0)), (A, (0.0, 0.0, 0.0, 0.0)))
        self.assertEqual(self.submit_raw(0, c.byref(pad())), DEVICE_DISCONNECTED)
        self.connect(1, pad(X))
        self.assertEqual(self.state().buttons, X)

    def test_p07_focus_releases_the_keyboard(self):
        self.restart({"keys": {"a": "Space", "rightTrigger": "Mouse0"}})
        self.connect(0, pad(B))
        self.key(0x39)
        self.mouse(flags=LEFT_DOWN, dx=100, elapsed=2000)
        self.assertEqual(self.focus(0), OK)
        self.assertEqual(self.state().values(), expected(pad(B)), "background controller input is kept")
        self.key(0x39)
        self.mouse(flags=LEFT_DOWN, dx=100, elapsed=2000)
        self.assertEqual(self.state().values(), expected(pad(B)))
        self.assertEqual(self.focus(1), OK)
        self.mouse(dx=100, elapsed=2000)
        self.assertEqual(self.state().values(), expected(pad(B)), "the mouse waits for an assigned press")
        self.key(0x39)
        self.assertEqual(self.state().buttons, A | B)

    def test_p08_profile_validation(self):
        os.environ[PROFILE_VARIABLE] = "{}"
        self.restart({})
        self.assertEqual(self.key_raw(0x39, 0, 0x20), ILLEGAL_METHOD_CALL)
        self.assertEqual(self.input.current()[0], READING_NOT_FOUND)
        self.connect(0, pad(A, lx=0.123, rt=0.456))
        self.assertEqual(self.state().buttons, A)
        self.close((self.state().left_x, self.state().right_trigger), 0.123, 0.456)
        for item in reversed(self.held):
            item.release()
        self.held.clear()
        self.assertEqual(self.input.release(), 0)
        self.input = None
        for text in ("", "[]", '{"unknown": 1}', '{"buttons": {"moveUp": "a"}}', '{"leftStick": {"deadZone": 51}}',
                     '{"rightTrigger": {"end": 59}}', '{"mouse": {"sensitivity": 9}}', '{"keys": {"a": "not a key"}}',
                     '{"vibration": {"grips": 101}}'):
            with self.subTest(text=text):
                os.environ[PROFILE_VARIABLE] = text or " "
                out = PTR(1)
                self.assertEqual(self.dll.GameInputCreate(c.byref(out)), INVALID_ARGUMENT)
                self.assertIsNone(out.value)

    def test_p09_host_source_with_keyboard(self):
        self.assertEqual(self.input.release(), 0)
        os.environ[PROFILE_VARIABLE] = json.dumps({"keys": {"a": "F24", "b": "Space"}})
        self.assertEqual(self.select(HOST), OK)
        for _ in range(3):
            self.input = Input(self.dll)
            device = self.keep(self.current().device())
            self.assertEqual(device.status(), STATUS_ACTIVE)
            self.assertEqual(self.key_raw(0x39, 0, 0x20), ILLEGAL_METHOD_CALL)
            self.assertEqual(self.state().buttons, 0)
            for item in reversed(self.held):
                item.release()
            self.held.clear()
            self.assertEqual(self.input.release(), 0)
        self.input = Input(self.dll)


    def pipe(self, product, input_bytes, output_bytes):
        pipe = ReportPipe(self, product, input_bytes, output_bytes)
        self.addCleanup(pipe.close)
        return pipe

    def eventually(self, read, wanted, message=None):
        limit = time.monotonic() + 5
        while (value := read()) != wanted and time.monotonic() < limit:
            time.sleep(0.002)
        self.assertEqual(value, wanted, message)

    def sample(self, slot=0):
        identifier = b"SXNG" + bytes((REPLAY, slot)) + bytes(26)
        result, device = self.input.find(identifier)
        if result != OK:
            return None
        result, reading = self.input.current(KIND_GAMEPAD, device)
        device.release()
        if result != OK:
            return None
        values = reading.gamepad().values()
        reading.release()
        return values

    def verify_controls(self, pipe, header, body):
        def check(wanted, **fields):
            pipe.send(header + body(**fields))
            self.eventually(self.sample, expected(wanted), str(fields))

        check(pad())
        for index, buttons in enumerate(HAT):
            check(pad(buttons), face=index)
        for bit, button in ((0x10, X), (0x20, A), (0x40, B), (0x80, Y)):
            check(pad(button), face=bit | 8)
        for bit, button in ((0x1, LEFT_SHOULDER), (0x2, RIGHT_SHOULDER), (0x4, 0), (0x8, 0), (0x10, VIEW), (0x20, MENU),
                            (0x40, LEFT_THUMB), (0x80, RIGHT_THUMB)):
            check(pad(button), shoulders=bit)
        check(pad(lt=1.0, rt=0.2), triggers=(255, 51))
        check(pad(lx=-1.0, ly=1.0, rx=1.0, ry=-1.0), sticks=(0, 0, 255, 255))
        check(pad(lx=1 / 127, ly=-1 / 127, rx=-1.0, ry=1.0), sticks=(129, 129, 1, 1))

    def test_h01_wired_reports(self):
        for product, body, output in ((DUALSENSE, extended, 48), (DUALSHOCK4, compact, 32)):
            with self.subTest(product=hex(product)):
                pipe = self.pipe(product, 64, output)
                self.verify_controls(pipe, b"\x01", body)
                pipe.close()
                self.eventually(self.sample, None)

    def test_h02_wireless_reports(self):
        for product, size, header, body in ((DUALSENSE, 78, b"\x31\x10", extended), (DUALSHOCK4, 547, b"\x11\xc0\x00", compact)):
            with self.subTest(product=hex(product)):
                pipe = self.pipe(product, size, size)
                self.verify_controls(pipe, b"\x01", compact)
                self.verify_controls(pipe, header, body)
                before = self.current().sequence()
                pipe.send(b"\x7f" + bytes(20))
                pipe.send(header + body(face=8 | 0x20))
                self.eventually(self.sample, expected(pad(A)))
                self.assertEqual(self.current().sequence(), before + 1, "unknown reports are ignored")
                pipe.close()
                self.eventually(self.sample, None)

    def test_h03_empty_adapter(self):
        pipe = self.pipe(DUALSHOCK4_ADAPTER, 64, 32)
        empty = bytearray(b"\x01" + compact()).ljust(64, b"\0")
        empty[31] = 0x4
        pipe.send(empty)
        time.sleep(0.05)
        self.assertIsNone(self.sample())
        pipe.send(b"\x01" + compact(face=0x28))
        self.eventually(self.sample, expected(pad(A)))
        pipe.send(empty)
        self.eventually(self.sample, None)
        self.assertEqual(self.device_status(0), 0)

    def device_status(self, slot):
        result, device = self.input.find(b"SXNG" + bytes((REPLAY, slot)) + bytes(26))
        self.assertEqual(result, OK)
        status = device.status()
        device.release()
        return status

    def test_h04_slots_and_reconnection(self):
        self.connect(0, pad(Y))
        first, second = self.pipe(DUALSENSE, 64, 48), self.pipe(DUALSHOCK4, 64, 32)
        first.send(b"\x01" + extended(face=0x28))
        self.eventually(lambda: self.sample(1), expected(pad(A)))
        second.send(b"\x01" + compact(face=0x48))
        self.eventually(lambda: self.sample(2), expected(pad(B)))
        self.assertEqual(self.sample(0), expected(pad(Y)))
        first.close()
        self.eventually(lambda: self.sample(1), None)
        self.assertEqual(self.device_status(1), 0)
        third = self.pipe(DUALSENSE, 78, 78)
        third.send(b"\x01" + compact(face=0x88))
        self.eventually(lambda: self.sample(1), expected(pad(Y)))
        self.assertEqual(self.sample(2), expected(pad(B)))

    def test_h05_vibration_reports(self):
        wired = {DUALSENSE: (48, bytes((2, 3, 0, 128, 255))), DUALSHOCK4: (32, bytes((5, 1, 0, 0, 128, 255)))}
        for product, (size, prefix) in wired.items():
            with self.subTest(product=hex(product)):
                pipe = self.pipe(product, 64, size)
                pipe.send(b"\x01" + (extended if product == DUALSENSE else compact)())
                self.eventually(self.sample, expected(pad()))
                device = self.device_at(0)
                self.assertIsNone(pipe.receive(0.05), "no output before the first request")
                device.rumble(Rumble(1.0, 0.5, 0.0, 0.0))
                self.assertEqual(pipe.receive(), prefix.ljust(size, b"\0"))
                device.rumble(None)
                self.assertEqual(pipe.receive(), prefix[:-2].ljust(size, b"\0"))
                pipe.close()
                self.eventually(self.sample, None)
        for product, size, body in ((DUALSENSE, 78, extended), (DUALSHOCK4, 547, compact)):
            with self.subTest(product=hex(product), wireless=True):
                pipe = self.pipe(product, size, size)
                pipe.send(b"\x01" + compact())
                self.eventually(self.sample, expected(pad()))
                device = self.device_at(0)
                for sequence, (low, high) in enumerate(((1.0, 0.5), (0.5, 1.0))):
                    device.rumble(Rumble(low, high, 0.0, 0.0))
                    report = pipe.receive()
                    motors = bytes((round(high * 255), round(low * 255)))
                    header = (bytes((0x31, sequence << 4, 0x10, 3, 0)) if product == DUALSENSE
                              else bytes((0x11, 0xC0, 0x20, 0xF1, 4, 0)))
                    self.assertEqual(report[:len(header) + 2], header + motors)
                    checksum = zlib.crc32(b"\xa2" + report[:74])
                    self.assertEqual(int.from_bytes(report[74:78], "little"), checksum)
                    self.assertFalse(any(report[78:]))
                pipe.close()
                self.eventually(self.sample, None)

    def device_at(self, slot):
        result, device = self.input.find(b"SXNG" + bytes((REPLAY, slot)) + bytes(26))
        self.assertEqual(result, OK)
        return self.keep(device)

    def test_h06_vibration_lifetime(self):
        pipe = self.pipe(DUALSENSE, 64, 48)
        pipe.send(b"\x01" + extended())
        self.eventually(self.sample, expected(pad()))
        device = self.device_at(0)
        device.rumble(Rumble(1.0, 1.0, 0.0, 0.0))
        on, off = bytes((2, 3, 0, 255, 255)).ljust(48, b"\0"), bytes((2, 3)).ljust(48, b"\0")
        self.assertEqual(pipe.receive(), on)
        started = time.monotonic()
        self.assertEqual(pipe.receive(), on, "active vibration is refreshed")
        self.assertGreater(time.monotonic() - started, 1.5)
        self.input.focus_policy(DISABLE_BACKGROUND_INPUT)
        self.assertEqual(self.focus(0), OK)
        self.assertEqual(pipe.receive(), off)
        self.assertEqual(self.focus(1), OK)
        self.assertEqual(pipe.receive(), on)
        for item in reversed(self.held):
            item.release()
        self.held.clear()
        self.assertEqual(self.input.release(), 0)
        self.assertEqual(pipe.receive(), off, "vibration stops with the hub")
        self.input = Input(self.dll)

    def test_h07_profile_and_keyboard(self):
        self.restart({"buttons": {"a": "b", "b": "a"}, "keys": {"y": "Space"}, "vibration": {"grips": 50}})
        pipe = self.pipe(DUALSENSE, 64, 48)
        pipe.send(b"\x01" + extended(face=0x28))
        self.eventually(self.sample, expected(pad(B)))
        self.key(0x39)
        self.assertEqual(self.sample(), expected(pad(B | Y)))
        self.device_at(0).rumble(Rumble(1.0, 0.0, 0.0, 0.0))
        self.assertEqual(pipe.receive()[3:5], bytes((0, 128)))
        pipe.close()
        self.eventually(self.sample, expected(pad(Y)), "the keyboard keeps the slot connected")

    def test_h08_invalid_devices(self):
        missing = r"\\.\pipe\sxng-input-missing"
        for arguments in ((missing, SONY, 0x1234, 64, 48), (missing, 0x045E, DUALSENSE, 64, 48),
                          (missing, SONY, 0x10000 | DUALSENSE, 64, 48), ("", SONY, DUALSENSE, 64, 48),
                          (None, SONY, DUALSENSE, 64, 48), ("x" * 600, SONY, DUALSENSE, 64, 48)):
            self.assertEqual(self.device_raw(*arguments), INVALID_ARGUMENT)
        self.assertEqual(self.device_raw(missing, SONY, DUALSENSE, 64, 48), OK)
        pipe = self.pipe(DUALSENSE, 64, 48)
        pipe.send(b"\x01" + extended(face=0x18))
        self.eventually(self.sample, expected(pad(X)))
        self.assertEqual(self.input.release(), 0)
        self.assertEqual(self.device_raw(missing, SONY, DUALSENSE, 64, 48), ILLEGAL_METHOD_CALL)
        self.assertEqual(self.select(HOST), OK)
        self.input = Input(self.dll)
        self.assertEqual(self.device_raw(missing, SONY, DUALSENSE, 64, 48), ILLEGAL_METHOD_CALL)
        self.assertEqual(self.input.release(), 0)
        self.assertEqual(self.select(REPLAY), OK)
        self.input = Input(self.dll)


def main():
    global DIRECTORY
    parser = argparse.ArgumentParser(description="Verify the gamepad input adapter with synthetic replay")
    parser.add_argument("directory", type=Path, help="Engine output directory containing gameinput.dll")
    arguments, remaining = parser.parse_known_args()
    DIRECTORY = arguments.directory.resolve()
    unittest.main(argv=[__file__, "-v", *remaining])


if __name__ == "__main__":
    main()
