import argparse
import ctypes as c
from ctypes import wintypes as w
import importlib.util
import json
import os
from pathlib import Path
import shutil
import struct
import subprocess
import tempfile
import time
import unittest
import uuid


HERE = Path(__file__).resolve().parent
RUNNER = None
DESKTOP = False
VARIABLE = "SXNG_INPUT_PROFILE"
A, B, Y, KEYBOARD = 0x4, 0x8, 0x20, 0x80000000
RAW = (3000, 4000, 4500, 0)
PROFILE = {
    "schemaVersion": 1,
    "buttons": {"a": "b", "b": "a"},
    "leftStick": {"deadZone": 20, "outerZone": 80, "invertX": True},
    "leftTrigger": {"start": 20, "end": 70},
    "keys": {"y": "Space", "x": "Lang5", "a": None},
}


def load_toolchain():
    location = HERE.parent / "guest-execution/check.py"
    spec = importlib.util.spec_from_file_location("sxng_guest_toolchain", location)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def build(directory, name, environment, library, *defines):
    output = directory / name
    compiler = shutil.which("cl.exe", path=environment.get("Path") or environment.get("PATH"))
    result = subprocess.run([
        compiler, "/nologo", "/std:c17", "/W4", "/WX", "/O1", "/MT", *(f"/D{define}" for define in defines),
        str(HERE / "session.c"), f"/Fe:{output}", "/link", "kernel32.lib", "user32.lib", "gdi32.lib", str(library),
        "/INCREMENTAL:NO",
    ], cwd=directory, env=environment, capture_output=True, timeout=60)
    if result.returncode != 0:
        raise RuntimeError(result.stdout.decode(errors="replace"))
    return output


class KeyboardInput(c.Structure):
    _fields_ = [("vk", w.WORD), ("scan", w.WORD), ("flags", w.DWORD), ("time", w.DWORD), ("extra", c.c_void_p)]


class MouseInput(c.Structure):
    _fields_ = [("dx", w.LONG), ("dy", w.LONG), ("data", w.DWORD), ("flags", w.DWORD), ("time", w.DWORD),
                ("extra", c.c_void_p)]


class Event(c.Structure):
    class Data(c.Union):
        _fields_ = [("keyboard", KeyboardInput), ("mouse", MouseInput)]

    _fields_ = [("type", w.DWORD), ("data", Data)]


def send_key(scan, down):
    event = Event(1, Event.Data(keyboard=KeyboardInput(0, scan, 0x8 | (0 if down else 0x2), 0, None)))
    return c.windll.user32.SendInput(1, c.byref(event), c.sizeof(event))


def send_motion(dx, dy):
    event = Event(0, Event.Data(mouse=MouseInput(dx, dy, 0, 0x1, 0, None)))
    return c.windll.user32.SendInput(1, c.byref(event), c.sizeof(event))


class SessionCheck(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        temporary = tempfile.TemporaryDirectory(prefix="sxng-input-")
        cls.addClassCleanup(temporary.cleanup)
        cls.root = Path(temporary.name).resolve()
        environment = load_toolchain().msvc_environment()
        library = RUNNER.parent / "gameinput.dll.lib"
        cls.scripted = build(cls.root, "scripted.exe", environment, library)
        cls.windowed = build(cls.root, "windowed.exe", environment, library, "WINDOWED")

    def setUp(self):
        temporary = tempfile.TemporaryDirectory(prefix="case-", dir=self.root)
        self.addCleanup(temporary.cleanup)
        self.case = Path(temporary.name)
        self.data = self.case / "data"
        self.data.mkdir()
        self.profile = self.case / "perfil ñ.json"
        self.identity = str(uuid.uuid4())

    def write(self, profile):
        self.profile.write_text(profile if isinstance(profile, str) else json.dumps(profile), encoding="utf-8")

    def arguments(self, command, *extra, image=None):
        return [str(RUNNER), command, str(image or self.scripted), "--data-dir", str(self.data), "--installation",
                self.identity, *map(str, extra)]

    def execute(self, arguments, environment=None):
        return subprocess.run(arguments, capture_output=True, timeout=60, env=environment)

    def accepted(self, command, *extra, environment=None):
        result = self.execute(self.arguments(command, *extra), environment)
        self.assertEqual(result.returncode, 0, result.stderr.decode(errors="replace"))
        return json.loads(result.stdout)

    def observed(self, report):
        self.assertEqual(report["guestExitCode"], 0)
        observation = report["guestObservation"]
        return observation["marker"], struct.unpack("<4h", struct.pack("<Q", observation["value"]))

    def test_s01_profile_reaches_the_guest(self):
        self.write(PROFILE)
        report = self.accepted("run", "--input-profile", self.profile)
        self.assertEqual(self.observed(report), (B | Y | KEYBOARD, (-3000, 4000, 5000, 0)))
        self.assertEqual(report["session"]["input"]["ignoredKeys"], ["Lang5"])

    def test_s02_input_is_unchanged_without_a_profile(self):
        report = self.accepted("run")
        self.assertEqual(self.observed(report), (A, RAW))
        self.assertEqual(report["session"]["input"], {"profile": None, "ignoredKeys": []})
        inherited = dict(os.environ, **{VARIABLE: json.dumps({"buttons": {"a": None}})})
        self.assertEqual(self.observed(self.accepted("run", environment=inherited)), (A, RAW))
        state = self.case / "state"
        state.mkdir()
        result = self.execute([str(RUNNER), "run", str(self.scripted), "--state-dir", str(state)], inherited)
        self.assertEqual(self.observed(json.loads(result.stdout)), (A, RAW))

    def test_s03_session_reports_the_effective_profile(self):
        self.write(PROFILE)
        profile = self.accepted("session", "--input-profile", self.profile)["session"]["input"]["profile"]
        self.assertEqual(profile["leftStick"], {"deadZone": 20, "outerZone": 80, "curve": "linear", "invertX": True,
                                                "invertY": False})
        self.assertEqual(profile["rightTrigger"], {"start": 0, "end": 100})
        self.assertEqual(profile["keys"], PROFILE["keys"])

    def test_s04_rejected_profiles_leave_the_data_untouched(self):
        cases = {
            "schema": {"schemaVersion": 2}, "missing schema": {}, "field": {"schemaVersion": 1, "color": 1},
            "range": {"schemaVersion": 1, "mouse": {"sensitivity": 401}}, "text": "not json",
            "size": {"schemaVersion": 1, "padding": "x" * 70_000}, "missing": None,
        }
        for name, content in cases.items():
            with self.subTest(name=name):
                self.profile.unlink(missing_ok=True)
                if content is not None:
                    self.write(content)
                for command in ("session", "run"):
                    result = self.execute(self.arguments(command, "--input-profile", self.profile))
                    self.assertEqual((result.returncode, result.stdout), (6, b""))
                    self.assertEqual(json.loads(result.stderr)["phase"], "input")
                self.assertEqual(list(self.data.iterdir()), [])

    def test_s05_profile_requires_one_installation(self):
        self.write(PROFILE)
        state = self.case / "state"
        state.mkdir()
        option = ["--input-profile", str(self.profile)]
        commands = [
            [str(RUNNER), "run", str(self.scripted), "--state-dir", str(state), *option],
            [str(RUNNER), "inspect", str(self.scripted), *option],
            self.arguments("run", *option, *option),
            self.arguments("run", "--input-profile", ""),
            self.arguments("run", "--input-profile"),
        ]
        for command in commands:
            with self.subTest(command=command[1:]):
                result = self.execute(command)
                self.assertEqual(result.returncode, 2)
                self.assertEqual(json.loads(result.stderr)["phase"], "arguments")

    def windowed_session(self, action):
        self.write({"schemaVersion": 1, "keys": {"y": "F24", "rightTrigger": "Mouse4"}})
        process = subprocess.Popen(self.arguments("run", "--input-profile", self.profile, image=self.windowed),
                                   stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        user = c.windll.user32
        user.FindWindowW.restype = w.HWND
        user.GetForegroundWindow.restype = w.HWND
        user.PostMessageW.argtypes = [w.HWND, w.UINT, w.WPARAM, w.LPARAM]
        user.SetForegroundWindow.argtypes = [w.HWND]
        user.GetClipCursor.argtypes = [c.POINTER(w.RECT)]
        try:
            limit = time.monotonic() + 5
            while not (window := user.FindWindowW("SxngInputCheck", None)):
                self.assertLess(time.monotonic(), limit, "the synthetic window did not open")
                time.sleep(0.02)
            time.sleep(0.2)
            action(user, window)
        finally:
            if window := user.FindWindowW("SxngInputCheck", None):
                user.PostMessageW(window, 0x10, 0, 0)
            output, errors = process.communicate(timeout=20)
        self.assertEqual(process.returncode, 0, errors.decode(errors="replace"))
        observation = json.loads(output)["guestObservation"]
        return observation["marker"], observation["value"]

    def test_s06_host_keyboard_and_mouse(self):
        if not DESKTOP:
            self.skipTest("requires --desktop: takes the foreground for about one second")
        previous = c.windll.user32.GetForegroundWindow()
        clips = []

        def interact(user, window):
            user.SetForegroundWindow(window)
            time.sleep(0.1)
            if user.GetForegroundWindow() != window:
                self.skipTest("Windows did not grant the foreground")
            area = w.RECT()
            send_key(0x76, True)
            for _ in range(60):
                send_motion(6, 0)
                time.sleep(0.004)
            user.GetClipCursor(c.byref(area))
            clips.append((area.right - area.left, area.bottom - area.top))
            send_key(0x76, False)
            time.sleep(0.05)

        try:
            buttons, peak = self.windowed_session(interact)
        finally:
            c.windll.user32.SetForegroundWindow(w.HWND(previous))
        self.assertEqual(buttons, Y)
        self.assertGreater(peak, 2000)
        self.assertEqual(clips, [(720, 420)])
        area = w.RECT()
        c.windll.user32.GetClipCursor(c.byref(area))
        self.assertGreater(area.right - area.left, 720, "the pointer is released with the session")


def create_title(directory):
    directory.mkdir(parents=True)
    with tempfile.TemporaryDirectory(prefix="sxng-input-") as temporary:
        built = build(Path(temporary), "input-check.exe", load_toolchain().msvc_environment(),
                      RUNNER.parent / "gameinput.dll.lib", "WINDOWED")
        shutil.copyfile(built, directory / built.name)
    (directory / "MicrosoftGame.config").write_text("""<?xml version="1.0" encoding="utf-8"?>
<Game configVersion="1">
  <Identity Name="SXNG.InputCheck" Publisher="CN=SXNG" Version="1.0.0.0"/>
  <TitleId>0000F00D</TitleId>
  <ExecutableList><Executable Name="input-check.exe"/></ExecutableList>
  <ShellVisuals DefaultDisplayName="SXNG input check"/>
</Game>
""", encoding="utf-8")


def main():
    global RUNNER, DESKTOP
    parser = argparse.ArgumentParser(description="Verify input profiles through complete sessions")
    parser.add_argument("runner", type=Path)
    parser.add_argument("--desktop", action="store_true", help="also send real keyboard and mouse input")
    parser.add_argument("--build-title", type=Path, metavar="DIRECTORY",
                        help="write the interactive input check as an installable title and exit")
    arguments, remaining = parser.parse_known_args()
    RUNNER = arguments.runner.resolve()
    if arguments.build_title:
        create_title(arguments.build_title.resolve())
        return
    DESKTOP = arguments.desktop
    unittest.main(argv=[__file__, "-v", *remaining])


if __name__ == "__main__":
    main()
