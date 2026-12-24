import argparse
import importlib.util
import json
import os
from pathlib import Path
import random
import shutil
import struct
import subprocess
import tempfile
import time
import unittest
import uuid


HERE = Path(__file__).resolve().parent
RUNNER = None
MODULES = ("acphal.dll", "chad.dll", "d3d12_xs.dll", "xapu.dll", "xcrdapi.dll", "xg_xs.dll", "xmem.dll")
TEXTURE = (128, 64)
FRAME = (96, 64)
SPRITE = 8
TITLE_BUILDS = 1, 2
COMPLETE = 0x53434E45
SAVE_MAGIC = 0x56415331
ASSET_MAGIC = 0x54584531
PHASES = {
    1: "greeting", 2: "memory", 3: "asset", 4: "texture", 5: "restore", 6: "interaction",
    7: "audio memory", 8: "frame", 9: "save", 10: "probe",
}
ASSET_PHASE, RESTORE_PHASE, PROBE_PHASE = 3, 5, 10
NOT_IMPLEMENTED = 0x80004001
FILE_NOT_FOUND = 0x80070002
CREATE_DEFAULT_ERROR_MODE = 0x04000000
FIRST_STEPS = [(5, 3)] * 9 + [(-2, 4)] * 3
SECOND_STEPS = [(7, 9)] * 20 + [(-6, -1)] * 4


def load_toolchain():
    location = HERE.parent / "guest-execution/check.py"
    spec = importlib.util.spec_from_file_location("sxng_guest_toolchain", location)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def checksum(data):
    value = 2166136261
    for byte in data:
        value = (value ^ byte) * 16777619 & 0xFFFFFFFF
    return value


def texture():
    width, height = TEXTURE
    return b"".join(
        bytes((x * 2, y * 4, (x ^ y) & 0xFF, 255 if (x // 8 + y // 8) % 2 else 192))
        for y in range(height) for x in range(width)
    )


def advance(state, steps):
    x, y, count = state
    for dx, dy in steps:
        x = min(max(x + dx, 0), FRAME[0] - SPRITE)
        y = min(max(y + dy, 0), FRAME[1] - SPRITE)
        count += 1
    return x, y, count


def expected_frame(state):
    left, top, scroll = state
    pixels = texture()
    result = bytearray()
    for y in range(FRAME[1]):
        for x in range(FRAME[0]):
            start = (y * TEXTURE[0] + (x + scroll) % TEXTURE[0]) * 4
            red, green, blue, alpha = pixels[start:start + 4]
            if left <= x < left + SPRITE and top <= y < top + SPRITE:
                red, green, blue = 255 - red, 255 - green, 255 - blue
            result += bytes((red, green, blue, alpha))
    return bytes(result)


def expected_save(run, state, build):
    fields = struct.pack("<IIiiII", SAVE_MAGIC, run, *state, build)
    return fields + struct.pack("<I", checksum(fields))


class EndToEndCheck(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        temporary = tempfile.TemporaryDirectory(prefix="sxng-e2e-")
        cls.addClassCleanup(temporary.cleanup)
        cls.root = Path(temporary.name).resolve()
        cls.toolchain = load_toolchain()
        cls.env = cls.toolchain.msvc_environment()
        cls.output = RUNNER.parent
        libraries = [cls.output / f"{name}.lib" for name in MODULES]
        cls.scenes = {
            build: cls.compile(f"scene-{build}.exe", "scene.c", f"TITLE_BUILD={build}", libraries=libraries)
            for build in TITLE_BUILDS
        }
        cls.helper = cls.compile("helper.dll", "module.c")
        cls.early = cls.compile("early.exe", "early.c", libraries=[cls.helper.with_suffix(".lib")])
        cls.bare = cls.root / "bare" / RUNNER.name
        cls.bare.parent.mkdir()
        shutil.copyfile(RUNNER, cls.bare)

    @classmethod
    def compile(cls, name, source, *defines, libraries=()):
        directory = cls.root / f"build-{name}-{'-'.join(defines).replace('=', '')}"
        directory.mkdir()
        output = directory / name
        compiler = shutil.which("cl.exe", path=cls.env.get("Path") or cls.env.get("PATH"))
        result = subprocess.run([
            compiler, "/nologo", "/std:c17", "/W4", "/WX", "/O1", "/MT",
            *(["/LD"] if output.suffix == ".dll" else []),
            *(f"/D{define}" for define in defines), str(HERE / source), f"/Fe:{output}",
            "/link", "kernel32.lib", *map(str, libraries), "/INCREMENTAL:NO",
        ], cwd=directory, env=cls.env, capture_output=True, timeout=60)
        if result.returncode != 0:
            raise RuntimeError(result.stdout.decode(errors="replace"))
        return output

    def setUp(self):
        temporary = tempfile.TemporaryDirectory(prefix="case-", dir=self.root)
        self.addCleanup(temporary.cleanup)
        self.case = Path(temporary.name)
        self.data = self.case / "data"
        self.data.mkdir()
        self.title = self.case / "Synthetic título 1"
        self.title.mkdir()
        self.image = self.title / "scene.exe"
        self.install(1)
        pixels = texture()
        (self.title / "scene.pak").write_bytes(struct.pack("<II", ASSET_MAGIC, checksum(pixels)) + pixels)

    def install(self, build):
        shutil.copyfile(self.scenes[build], self.image)

    def invoke(self, *arguments, runner=None, env=None, flags=0):
        environment = {key: value for key, value in os.environ.items() if key != "SXNG_LAB_PROBE"}
        environment.update(env or {})
        return subprocess.run(
            [runner or RUNNER, *arguments], capture_output=True, encoding="utf-8", timeout=20,
            env=environment, creationflags=flags,
        )

    def launch(self, installation, env=None):
        result = self.invoke("run", self.image, "--data-dir", self.data, "--installation", installation, env=env)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(result.stderr, "")
        return json.loads(result.stdout)

    def saves(self, installation):
        return self.data / "installations" / installation / "saves"

    def interact(self, installation, run, steps):
        directory = self.saves(installation)
        directory.mkdir(parents=True, exist_ok=True)
        (directory / f"input-{run:04}.bin").write_bytes(b"".join(struct.pack("bb", *step) for step in steps))

    def play(self, installation, run, state, steps, build=1):
        if steps:
            self.interact(installation, run, steps)
        state = advance(state, steps)
        report = self.launch(installation)
        phase = report["guestObservation"]["marker"]
        self.assertEqual(phase, COMPLETE, f"{PHASES.get(phase)}: {report['guestObservation']['value']:#x}")
        self.assertEqual(report["guestExitCode"], 0)
        frame = (self.saves(installation) / f"frame-{run:04}.bin").read_bytes()
        self.assertEqual(frame, expected_frame(state))
        self.assertEqual(report["guestObservation"]["value"], checksum(frame))
        self.assertEqual((self.saves(installation) / f"slot-{run:04}.bin").read_bytes(), expected_save(run, state, build))
        self.assertEqual(report["session"]["installationId"], installation)
        return state, report

    def failure(self, *arguments, code, phase, **options):
        result = self.invoke(*arguments, **options)
        self.assertEqual((result.returncode, result.stdout), (code, ""), result.stderr)
        diagnostic = json.loads(result.stderr)
        self.assertEqual((diagnostic["schemaVersion"], diagnostic["phase"]), (1, phase))
        return diagnostic["message"]

    def link(self, image, runner=None, env=None):
        result = self.invoke("link", image, runner=runner, env=env)
        self.assertEqual((result.returncode, result.stderr), (0, ""))
        return json.loads(result.stdout)["modules"]

    def test_e01_cold_launch_interaction_save_and_relaunch(self):
        installation = str(uuid.uuid4())
        state, report = self.play(installation, 1, (0, 0, 0), FIRST_STEPS)
        self.assertEqual([event["event"] for event in report["events"]], [
            "imageValidated", "processStarted", "servicesConnected", "clockRead", "guestFinished", "processExited",
        ])
        cold = self.saves(installation) / "slot-0001.bin"
        saved = cold.read_bytes()
        state, _ = self.play(installation, 2, state, SECOND_STEPS)
        self.assertEqual(state[2], len(FIRST_STEPS) + len(SECOND_STEPS))
        self.assertEqual(cold.read_bytes(), saved)

    def test_e02_warm_relaunch_without_interaction_reproduces_the_frame(self):
        installation = str(uuid.uuid4())
        state, first = self.play(installation, 1, (0, 0, 0), FIRST_STEPS)
        for run in (2, 3):
            state, report = self.play(installation, run, state, [])
            self.assertEqual(report["guestObservation"]["value"], first["guestObservation"]["value"])

    def test_e03_installations_are_reproducible_and_isolated(self):
        first, second = str(uuid.uuid4()), str(uuid.uuid4())
        self.play(first, 1, (0, 0, 0), FIRST_STEPS)
        before = {path.name: path.read_bytes() for path in self.saves(first).iterdir()}
        self.play(second, 1, (0, 0, 0), FIRST_STEPS)
        self.assertEqual({path.name: path.read_bytes() for path in self.saves(second).iterdir()}, before)
        self.play(second, 2, advance((0, 0, 0), FIRST_STEPS), SECOND_STEPS)
        self.assertEqual({path.name: path.read_bytes() for path in self.saves(first).iterdir()}, before)

    def test_e04_title_update_resumes_the_saved_state(self):
        installation = str(uuid.uuid4())
        state, before = self.play(installation, 1, (0, 0, 0), FIRST_STEPS)
        self.install(2)
        _, after = self.play(installation, 2, state, SECOND_STEPS, build=2)
        self.assertNotEqual(after["session"]["build"], before["session"]["build"])
        self.assertIn(before["session"]["build"]["sha256"], json.dumps(after["session"]["buildChange"]))

    def test_e05_guest_failure_names_its_phase_and_recovers(self):
        installation = str(uuid.uuid4())
        state, _ = self.play(installation, 1, (0, 0, 0), FIRST_STEPS)
        asset = self.title / "scene.pak"
        content = asset.read_bytes()
        before = sorted(path.name for path in self.saves(installation).iterdir())
        asset.unlink()
        report = self.launch(installation)
        self.assertEqual(report["guestExitCode"], ASSET_PHASE)
        self.assertEqual(report["guestObservation"]["marker"], ASSET_PHASE)
        self.assertEqual(report["guestObservation"]["value"], FILE_NOT_FOUND)
        self.assertEqual(sorted(path.name for path in self.saves(installation).iterdir()), before)

        asset.write_bytes(content)
        slot = self.saves(installation) / "slot-0001.bin"
        saved = slot.read_bytes()
        slot.write_bytes(saved[:12] + bytes([saved[12] ^ 1]) + saved[13:])
        report = self.launch(installation)
        self.assertEqual((report["guestExitCode"], report["guestObservation"]["value"]), (RESTORE_PHASE, 0x101))
        self.assertEqual(sorted(path.name for path in self.saves(installation).iterdir()), before)
        slot.write_bytes(saved)
        self.play(installation, 2, state, SECOND_STEPS)

    def test_e06_linkage_reports_every_compatibility_module(self):
        modules = self.link(self.image)
        direct = {module["name"].lower(): module for module in modules if module["importedBy"] == "scene.exe"}
        self.assertEqual({name for name, module in direct.items() if module["source"] == "compatibility"}, set(MODULES))
        self.assertEqual(direct["kernel32.dll"]["source"], "system")
        for module in modules:
            with self.subTest(module=module["name"], importer=module["importedBy"]):
                self.assertNotEqual(module["source"], "missing")
                self.assertEqual(module["missingSymbols"], [])
                self.assertNotIn("unreadable", module)

    def test_e07_missing_modules_are_named_without_a_dialog(self):
        started = time.monotonic()
        message = self.failure(
            "run", self.image, "--state-dir", self.data, code=7, phase="load",
            runner=self.bare, flags=CREATE_DEFAULT_ERROR_MODE,
        )
        self.assertLess(time.monotonic() - started, 6)
        self.assertIn("0xC0000135", message)
        for name in MODULES:
            self.assertIn(f"{name} required by scene.exe was not found", message)
        missing = {module["name"] for module in self.link(self.image, self.bare) if module["source"] == "missing"}
        self.assertEqual(missing, set(MODULES))

    def early_guest(self, module):
        directory = self.case / f"early-{uuid.uuid4().hex}"
        directory.mkdir()
        image = directory / "early.exe"
        shutil.copyfile(self.early, image)
        if module is not None:
            shutil.copyfile(module, directory / "helper.dll")
        return image

    def test_e08_transitive_and_symbol_failures_name_the_importer(self):
        libraries = [self.output / "xmem.dll.lib"]
        dependent = self.compile("helper.dll", "module.c", "USE_MEMORY", libraries=libraries)
        image = self.early_guest(dependent)
        sources = {(module["name"], module["importedBy"]): module["source"] for module in self.link(image)}
        self.assertEqual(sources["helper.dll", "early.exe"], "application")
        self.assertEqual(sources["xmem.dll", "helper.dll"], "compatibility")
        message = self.failure("run", image, "--state-dir", self.data, code=7, phase="load", runner=self.bare)
        self.assertIn("xmem.dll required by helper.dll was not found", message)
        self.assertNotIn("helper.dll required by", message)

        image = self.early_guest(self.output / "xapu.dll")
        message = self.failure("run", image, "--state-dir", self.data, code=7, phase="load")
        self.assertIn("0xC0000139", message)
        self.assertIn("helper.dll does not export sxng_lab_present required by early.exe", message)

        truncated = self.case / "truncated.dll"
        truncated.write_bytes(self.helper.read_bytes()[:512])
        for module in (HERE / "module.c", truncated):
            with self.subTest(module=module.name):
                message = self.failure(
                    "run", self.early_guest(module), "--state-dir", self.data, code=7, phase="load",
                )
                self.assertIn("Windows could not load the guest process", message)
                self.assertIn("helper.dll required by early.exe is not usable", message)

        image = self.early_guest(self.compile("helper.dll", "module.c", "REJECT_ATTACH"))
        message = self.failure("run", image, "--state-dir", self.data, code=7, phase="load")
        self.assertIn("0xC0000142", message)
        self.assertIn("no missing import was identified", message)

    def test_e09_reported_search_order_matches_windows(self):
        staged = self.case / "staged"
        staged.mkdir()
        runner = Path(shutil.copy(RUNNER, staged))
        shutil.copyfile(self.compile("helper.dll", "module.c", "VALUE=5"), staged / "helper.dll")
        inherited = self.compile("helper.dll", "module.c", "VALUE=9")
        environment = {"PATH": f"{inherited.parent}{os.pathsep}{os.environ['PATH']}"}
        for source, module, selected, status in (
            ("application", self.helper, runner, "0x00000041"),
            ("compatibility", None, runner, "0x00000045"),
            ("environment", None, RUNNER, "0x00000049"),
        ):
            with self.subTest(source=source):
                image = self.early_guest(module)
                message = self.failure(
                    "run", image, "--state-dir", self.data, code=10, phase="protocol", runner=selected, env=environment,
                )
                self.assertIn(status, message)
                [linked] = [item for item in self.link(image, selected, environment) if item["name"] == "helper.dll"]
                self.assertEqual(linked["source"], source)
        message = self.failure("run", self.early_guest(None), "--state-dir", self.data, code=7, phase="load")
        self.assertIn("helper.dll required by early.exe was not found", message)

    def test_e10_module_guests_resolve_compatibility_modules(self):
        guest = self.compile("guest.dll", "module.c", "USE_MEMORY", "GUEST", libraries=[self.output / "xmem.dll.lib"])
        result = self.invoke("run", guest, "--state-dir", self.data)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(json.loads(result.stdout)["guestExitCode"], 1)
        message = self.failure("run", guest, "--state-dir", self.data, code=7, phase="load", runner=self.bare)
        self.assertIn("xmem.dll required by guest.dll was not found", message)

    def test_e13_delayed_modules_are_reported_without_blocking_launch(self):
        image = self.early_guest(self.compile(
            "helper.dll", "module.c", "USE_MEMORY", "SKIP_MEMORY",
            libraries=[self.output / "xmem.dll.lib", "delayimp.lib", "/DELAYLOAD:xmem.dll"],
        ))
        [module] = [item for item in self.link(image) if item["name"] == "xmem.dll"]
        self.assertEqual((module["source"], module["delayed"], module["missingSymbols"]), ("compatibility", True, []))
        [module] = [item for item in self.link(image, self.bare) if item["name"] == "xmem.dll"]
        self.assertEqual((module["source"], module["delayed"]), ("missing", True))
        message = self.failure("run", image, "--state-dir", self.data, code=10, phase="protocol", runner=self.bare)
        self.assertIn("0x00000041", message)

        [helper] = [item for item in self.link(image) if item["name"] == "helper.dll"]
        self.assertFalse(helper["delayed"])
        image.with_name("helper.dll").unlink()
        message = self.failure("run", image, "--state-dir", self.data, code=7, phase="load", runner=self.bare)
        self.assertNotIn("xmem.dll", message)

    def test_e12_damaged_link_tables_end_in_a_report(self):
        generator = random.Random(0xB05)
        directory = self.case / "damaged"
        directory.mkdir()
        image, helper = directory / "early.exe", directory / "helper.dll"
        originals = {image: self.early.read_bytes(), helper: self.helper.read_bytes()}
        outcomes = set()
        for variant in range(160):
            target = (image, helper)[variant % 2]
            for path, content in originals.items():
                path.write_bytes(content)
            content = bytearray(originals[target])
            pe, = struct.unpack_from("<I", content, 0x3C)
            sections, = struct.unpack_from("<H", content, pe + 6)
            optional, = struct.unpack_from("<H", content, pe + 20)
            table = pe + 24 + optional
            headers = {bytes(content[at:at + 8]).rstrip(b"\0"): at for at in range(table, table + sections * 40, 40)}
            address, size, offset = struct.unpack_from("<III", content, headers[b".rdata"] + 12)
            directory_entry = pe + 24 + 112 + (0 if target == helper else 8)
            rva, length = struct.unpack_from("<II", content, directory_entry)
            start = offset + rva - address
            regions = (range(directory_entry, directory_entry + 8), range(start, start + length))
            for _ in range(generator.randint(1, 4)):
                content[generator.choice(generator.choice(regions))] = generator.randrange(256)
            target.write_bytes(content)
            result = self.invoke("link", image)
            self.assertIn(result.returncode, (0, 5), (variant, result.stderr))
            json.loads(result.stdout if result.returncode == 0 else result.stderr)
            outcomes.add((target.name, result.returncode))
        self.assertEqual(outcomes, {("early.exe", 0), ("early.exe", 5), ("helper.dll", 0)})

    def test_e11_pending_services_are_reported_separately(self):
        for service, capability in (("apu", "audio processing"), ("dsp", "audio decoding"), ("queue", "asynchronous streaming")):
            with self.subTest(service=service):
                result = self.invoke(
                    "run", self.image, "--state-dir", self.data, env={"SXNG_LAB_PROBE": service},
                )
                if result.returncode != 0:
                    print(f"E2E_PENDING capability={capability!r} result=probe-ended-early")
                    continue
                report = json.loads(result.stdout)
                self.assertEqual(report["guestExitCode"], PROBE_PHASE)
                value = report["guestObservation"]["value"]
                state = "not-implemented" if value == NOT_IMPLEMENTED else "available-not-covered"
                print(f"E2E_PENDING capability={capability!r} result={state} status=0x{value:08X}")
        for capability in ("GPU rendering", "presentation", "input devices", "transactional saves"):
            print(f"E2E_PENDING capability={capability!r} result=no-guest-service")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("runner", type=Path, help="sxng-runner.exe beside the built compatibility modules")
    RUNNER = parser.parse_args().runner.resolve(strict=True)
    unittest.main(argv=[__file__], verbosity=2)
