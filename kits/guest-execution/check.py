import argparse
from concurrent.futures import ThreadPoolExecutor
import ctypes
from ctypes import wintypes
import hashlib
import json
import os
from pathlib import Path
import shutil
import struct
import subprocess
import tempfile
import unittest


SOURCE = Path(__file__).with_name("guest.c").resolve()
SESSION_SOURCE = Path(__file__).with_name("session.c").resolve()
EXE_SOURCE = Path(__file__).with_name("exe.c").resolve()
RUNNER = None


def msvc_environment():
    if os.environ.get("VSCMD_ARG_TGT_ARCH", "").lower() in ("x64", "amd64") and shutil.which("cl.exe"):
        return dict(os.environ)
    vswhere = Path(os.environ["ProgramFiles(x86)"]) / "Microsoft Visual Studio/Installer/vswhere.exe"
    install = subprocess.check_output([
        vswhere, "-latest", "-products", "*", "-requires", "Microsoft.VisualStudio.Component.VC.Tools.x86.x64",
        "-property", "installationPath", "-utf8",
    ], encoding="utf-8", timeout=15).strip()
    if not install:
        raise RuntimeError("MSVC x64 was not found. Use an x64 Developer PowerShell or install the C++ build tools.")
    vcvars = Path(install) / "VC/Auxiliary/Build/vcvars64.bat"
    cmd = os.environ["ComSpec"]
    result = subprocess.run(
        f'"{cmd}" /d /u /v:off /c call "{vcvars}" >nul && set',
        executable=cmd, capture_output=True, timeout=60, check=True,
    )
    return dict(line.split("=", 1) for line in result.stdout.decode("utf-16-le").splitlines()
                if "=" in line and not line.startswith("="))


def build_guest(root, name, env, *defines, source=SOURCE, dll=True):
    compiler = shutil.which("cl.exe", path=env.get("Path") or env.get("PATH"))
    if not compiler:
        raise RuntimeError("The MSVC x64 developer environment did not provide cl.exe.")
    output = root / name
    subprocess.run([
        compiler, "/nologo", "/std:c17", "/W4", "/WX", "/O1", "/MT",
        *(["/LD"] if dll else []),
        *(f"/D{define}" for define in defines), str(source), f"/Fe:{output}",
        "/link", "kernel32.lib", "/INCREMENTAL:NO",
    ], cwd=root, env=env, check=True, timeout=60)
    return output


def sha256(path):
    with path.open("rb") as file:
        return hashlib.file_digest(file, "sha256").hexdigest()


class GuestExecutionCheck(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        temporary = tempfile.TemporaryDirectory(prefix="sxng-guest-")
        cls.addClassCleanup(temporary.cleanup)
        cls.root = Path(temporary.name)
        env = msvc_environment()
        cls.guest = build_guest(cls.root, "guest.dll", env).rename(cls.root / "Guest x64 café 1.dll")
        cls.missing = build_guest(cls.root, "missing-entry.dll", env, "OMIT_ENTRY")
        cls.unavailable = build_guest(cls.root, "unavailable-service.dll", env, "REQUIRE_UNAVAILABLE")
        cls.reject_attach = build_guest(cls.root, "reject-attach.dll", env, "REJECT_ATTACH")
        cls.session = build_guest(cls.root, "session.dll", env, source=SESSION_SOURCE)
        cls.alias = build_guest(cls.root, "alias-check.dll", env, "CHECK_ALIAS", source=SESSION_SOURCE)
        cls.exe = build_guest(cls.root, "guest.exe", env, source=EXE_SOURCE, dll=False).rename(cls.root / "Guest x64 café 1.exe")

    def setUp(self):
        temporary = tempfile.TemporaryDirectory(prefix="session-", dir=self.root)
        self.addCleanup(temporary.cleanup)
        self.state = Path(temporary.name)

    def invoke(self, image, state=None, trace=False, variant=None):
        arguments = [RUNNER, "run", image, "--state-dir", self.state if state is None else state]
        if trace:
            arguments.append("--trace")
        env = dict(os.environ)
        env.pop("SXNG_LAB_VARIANT", None)
        if variant is not None:
            env["SXNG_LAB_VARIANT"] = variant
        with subprocess.Popen(
            arguments,
            stdout=subprocess.PIPE, stderr=subprocess.PIPE, encoding="utf-8", cwd=self.root, env=env,
        ) as process:
            try:
                stdout, stderr = process.communicate(timeout=15)
            except subprocess.TimeoutExpired as error:
                process.kill()
                _, stderr = process.communicate()
                lines = stderr.splitlines()
                phase = lines[-1] if lines else "runner startup"
                raise AssertionError(f"Runner timed out during {phase}") from error
            return process.pid, process.returncode, stdout, stderr

    def rejection(self, image, code, phase, message, state=None):
        digest = sha256(image)
        _, returncode, stdout, stderr = self.invoke(image, state)
        self.assertEqual(returncode, code, (stdout, stderr))
        self.assertEqual(stdout, "")
        diagnostic = json.loads(stderr)
        self.assertEqual(diagnostic["schemaVersion"], 1)
        self.assertEqual(diagnostic["phase"], phase)
        self.assertIn(message, diagnostic["message"])
        self.assertEqual(sha256(image), digest)

    def success(self):
        digest = sha256(self.guest)
        pid, returncode, stdout, stderr = self.invoke(self.guest)
        self.assertEqual(returncode, 0, (stdout, stderr))
        self.assertEqual(stderr, "")
        report = json.loads(stdout)
        self.assertEqual(report["schemaVersion"], 1)
        self.assertEqual(report["processId"], pid)
        self.assertEqual(report["guestExitCode"], 7)
        self.assertEqual(sha256(self.guest), digest)
        self.assertEqual(list(self.state.iterdir()), [])
        return report

    def test_l03_guest_calls_sxng_clock_in_runner_process(self):
        report = self.success()
        observation = report["guestObservation"]
        self.assertEqual(observation["processId"], report["processId"])
        [sample] = [event for event in report["events"] if event["event"] == "clockRead"]
        self.assertEqual(sample["calls"], 2)
        self.assertGreaterEqual(sample["lastNs"], 0)
        self.assertEqual(observation["value"], sample["lastNs"])

    def test_l04_native_tls_precedes_guest_entry(self):
        report = self.success()
        self.assertEqual(report["guestObservation"]["marker"], 0x544C5321)
        self.assertEqual([event["event"] for event in report["events"]], [
            "imageValidated", "moduleLoaded", "guestEntered", "clockRead", "guestReturned", "moduleReleased",
        ])

    def test_l05_required_export_missing(self):
        self.rejection(self.missing, 8, "link", "sxng_guest_entry_v1")

    def test_l05_required_service_unavailable(self):
        self.rejection(self.unavailable, 8, "link", "0x0000000000000008")

    def test_loader_init_failure_and_retry(self):
        self.rejection(self.reject_attach, 7, "load", "1114")
        self.success()

    def test_preflight_bad_image(self):
        image = self.state / "truncated.dll"
        image.write_bytes(self.guest.read_bytes()[:63])
        self.rejection(image, 5, "headers", "truncated")

    def test_preflight_incompatible_machine_and_non_executable(self):
        data = bytearray(self.guest.read_bytes())
        pe_offset, = struct.unpack_from("<I", data, 0x3C)
        incompatible = self.state / "arm64.dll"
        struct.pack_into("<H", data, pe_offset + 4, 0xAA64)
        incompatible.write_bytes(data)
        self.rejection(incompatible, 4, "headers", "0xAA64")
        struct.pack_into("<H", data, pe_offset + 4, 0x8664)
        flags, = struct.unpack_from("<H", data, pe_offset + 22)
        struct.pack_into("<H", data, pe_offset + 22, flags & ~0x0002)
        executable = self.state / "guest.exe"
        executable.write_bytes(data)
        self.rejection(executable, 5, "headers", "expected a PE executable image")

    def test_state_directory_required(self):
        self.rejection(self.guest, 6, "state", "", state=self.state / "missing")
        regular_file = self.state / "file"
        regular_file.write_text("state marker", encoding="utf-8")
        self.rejection(self.guest, 6, "state", "state path must be a directory", state=regular_file)
        self.assertEqual(regular_file.read_text(encoding="utf-8"), "state marker")

    def session_run(self, state, code=7, image=None):
        image = self.session if image is None else image
        digest = sha256(image)
        pid, returncode, stdout, stderr = self.invoke(image, state, trace=True)
        self.assertEqual(returncode, 0, (stdout, stderr))
        self.assertEqual(stderr.splitlines(), ["preflight", "load", "link", "guest", "cleanup", "unload"])
        report = json.loads(stdout)
        self.assertEqual(report["schemaVersion"], 1)
        self.assertEqual(report["processId"], pid)
        self.assertEqual(report["guestExitCode"], code, report)
        self.assertEqual(report["guestObservation"]["processId"], pid)
        self.assertEqual(sha256(image), digest)
        self.assertEqual(report["events"][-1]["event"], "moduleReleased")
        return report

    def test_l06_tls_isolated_and_worker_reaped_once(self):
        (self.state / "seed.bin").write_bytes(b"TLS")
        report = self.session_run(self.state)
        self.assertEqual(report["guestObservation"]["marker"], 0x4D41494E)
        self.assertNotIn("resourcesReleased", [event["event"] for event in report["events"]])

    def test_l07_round_trip_and_invalid_paths(self):
        payload = bytes(range(256))
        outside = self.state.parent / "sentinel.bin"
        outside.write_bytes(b"outside marker")
        self.addCleanup(outside.unlink)
        (self.state / "seed.bin").write_bytes(payload)
        initial = set(self.state.parent.iterdir())
        report = self.session_run(self.state)
        self.assertEqual((self.state / "result.bin").read_bytes(), payload)
        self.assertEqual(report["guestObservation"]["value"], len(payload))
        self.assertEqual({path.name for path in self.state.iterdir()}, {"seed.bin", "result.bin"})
        self.assertEqual(set(self.state.parent.iterdir()), initial)
        self.assertEqual(outside.read_bytes(), b"outside marker")

    def test_l07_rejects_file_alias_outside_session(self):
        outside = self.state.parent / "sentinel.bin"
        outside.write_bytes(b"outside marker")
        self.addCleanup(outside.unlink)
        (self.state / "alias.bin").hardlink_to(outside)
        (self.state / "seed.bin").write_bytes(b"input")
        self.session_run(self.state, image=self.alias)
        self.assertEqual(outside.read_bytes(), b"outside marker")
        self.assertEqual((self.state / "result.bin").read_bytes(), b"input")

    def test_l08_file_failure_drains_resources_then_retries(self):
        (self.state / "seed.bin").write_bytes(b"retry payload")
        output = self.state / "result.bin"
        result = b"existing output"
        output.write_bytes(result)
        report = self.session_run(self.state, code=91)
        self.assertEqual(report["events"][-2], {
            "event": "resourcesReleased", "threadsJoined": 1, "filesClosed": 1,
        })
        self.assertEqual(output.read_bytes(), result)
        output.unlink()
        self.session_run(self.state)
        self.assertEqual(output.read_bytes(), b"retry payload")

    def test_l09_concurrent_sessions_keep_distinct_state(self):
        contexts = [(self.state / "one", b"first session"), (self.state / "two", b"second\0session\xff")]
        for root, payload in contexts:
            root.mkdir()
            (root / "seed.bin").write_bytes(payload)
        with ThreadPoolExecutor(max_workers=2) as workers:
            reports = list(workers.map(self.session_run, (root for root, _ in contexts)))
        self.assertNotEqual(reports[0]["processId"], reports[1]["processId"])
        for root, payload in contexts:
            self.assertEqual((root / "result.bin").read_bytes(), payload)

    def exe_session(self, state, exit_code=7):
        digest = sha256(self.exe)
        pid, returncode, stdout, stderr = self.invoke(self.exe, state, trace=True)
        self.assertEqual(returncode, 0, (stdout, stderr))
        self.assertEqual(stderr.splitlines(), ["preflight", "process", "protocol", "wait"])
        report = json.loads(stdout)
        self.assertEqual(report["schemaVersion"], 1)
        self.assertEqual(report["processId"], pid)
        self.assertNotEqual(report["guestProcessId"], pid)
        self.assertEqual(report["guestExitCode"], exit_code)
        self.assertEqual(sha256(self.exe), digest)
        self.assertEqual(report["events"][-1]["event"], "processExited")
        return report

    def test_exe_native_entry_tls_and_session_services(self):
        payload = bytes(range(256))
        (self.state / "seed.bin").write_bytes(payload)
        report = self.exe_session(self.state)
        guest_pid, = struct.unpack("<I", (self.state / "pid.bin").read_bytes())
        self.assertEqual(report["guestProcessId"], guest_pid)
        self.assertEqual(report["guestObservation"]["processId"], guest_pid)
        self.assertEqual(report["guestObservation"]["marker"], 0x4D41494E)
        self.assertEqual([event["event"] for event in report["events"]], [
            "imageValidated", "processStarted", "servicesConnected", "clockRead", "guestFinished",
            "resourcesReleased", "processExited",
        ])
        self.assertEqual(report["events"][3]["calls"], 2)
        self.assertEqual(report["events"][3]["lastNs"], report["guestObservation"]["value"])
        self.assertEqual(report["events"][-2]["filesClosed"], 1)
        self.assertEqual((self.state / "result.bin").read_bytes(), payload)
        self.assertFalse((self.state.parent / "outside.bin").exists())

    def test_exe_file_conflict_then_retry(self):
        (self.state / "seed.bin").write_bytes(b"retry EXE")
        result = self.state / "result.bin"
        result.write_bytes(b"existing bytes")
        self.exe_session(self.state, exit_code=91)
        self.assertEqual(result.read_bytes(), b"existing bytes")
        result.unlink()
        self.exe_session(self.state)
        self.assertEqual(result.read_bytes(), b"retry EXE")

    def test_exe_concurrent_sessions_keep_distinct_state(self):
        contexts = [(self.state / "one", b"EXE session A"), (self.state / "two", b"EXE session B\0\xff")]
        for root, payload in contexts:
            root.mkdir()
            (root / "seed.bin").write_bytes(payload)
        with ThreadPoolExecutor(max_workers=2) as workers:
            reports = list(workers.map(self.exe_session, (root for root, _ in contexts)))
        self.assertNotEqual(reports[0]["guestProcessId"], reports[1]["guestProcessId"])
        for root, payload in contexts:
            self.assertEqual((root / "result.bin").read_bytes(), payload)

    def test_exe_rejects_bad_version_capability_and_frame(self):
        for variant, code, phase, message in [
            ("version", 8, "handshake", "version 2"),
            ("unknown-service", 8, "link", "0x0000000000000002"),
            ("frame", 10, "protocol", "frame size"),
        ]:
            with self.subTest(variant=variant):
                _, returncode, stdout, stderr = self.invoke(self.exe, variant=variant)
                self.assertEqual(returncode, code, (stdout, stderr))
                self.assertEqual(stdout, "")
                diagnostic = json.loads(stderr)
                self.assertEqual(diagnostic["phase"], phase)
                self.assertIn(message, diagnostic["message"])
                self.assertEqual(list(self.state.iterdir()), [])

    def test_exe_deadline_reaps_guest_process(self):
        (self.state / "seed.bin").write_bytes(b"deadline")
        _, returncode, stdout, stderr = self.invoke(self.exe, trace=True, variant="stall")
        self.assertEqual(returncode, 11, (stdout, stderr))
        self.assertEqual(stdout, "")
        lines = stderr.splitlines()
        self.assertEqual(lines[:-1], ["preflight", "process", "protocol", "wait"])
        self.assertEqual(json.loads(lines[-1])["phase"], "wait")
        guest_pid, = struct.unpack("<I", (self.state / "pid.bin").read_bytes())

        kernel = ctypes.WinDLL("kernel32", use_last_error=True)
        kernel.OpenProcess.argtypes = [wintypes.DWORD, wintypes.BOOL, wintypes.DWORD]
        kernel.OpenProcess.restype = wintypes.HANDLE
        kernel.WaitForSingleObject.argtypes = [wintypes.HANDLE, wintypes.DWORD]
        kernel.WaitForSingleObject.restype = wintypes.DWORD
        kernel.CloseHandle.argtypes = [wintypes.HANDLE]
        kernel.CloseHandle.restype = wintypes.BOOL
        handle = kernel.OpenProcess(0x00100000, False, guest_pid)
        if handle:
            try:
                self.assertEqual(kernel.WaitForSingleObject(handle, 0), 0)
            finally:
                kernel.CloseHandle(handle)
        else:
            self.assertEqual(ctypes.get_last_error(), 87)

    def test_exe_refuses_script_suffix_before_launch(self):
        renamed = self.state / "guest.cmd"
        shutil.copyfile(self.exe, renamed)
        self.rejection(renamed, 5, "headers", "must end in .exe")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("runner", type=Path)
    parsed = parser.parse_args()
    RUNNER = parsed.runner.resolve(strict=True)
    unittest.main(argv=[__file__], verbosity=2)
