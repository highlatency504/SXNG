import argparse
from concurrent.futures import ThreadPoolExecutor
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import time
import unittest


GUEST_KIT = Path(__file__).resolve().parents[1] / "guest-execution/check.py"
FIRST = "1f0c1b52-6f4e-4a53-9d0e-0a4c2f6f9b11"
SECOND = "8a7d2f60-3c11-4e0b-b6a5-5d7e9c0f2a34"
RUNNER = None
ENGINE = None


def load_guest_kit():
    spec = importlib.util.spec_from_file_location("sxng_guest_kit", GUEST_KIT)
    kit = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(kit)
    return kit


def cargo():
    found = shutil.which("cargo.exe")
    return found or str(Path(os.environ["USERPROFILE"]) / ".cargo/bin/cargo.exe")


def tree(root):
    return {
        path.relative_to(root).as_posix(): path.read_bytes() if path.is_file() else None
        for path in sorted(root.rglob("*"))
    }


class EngineLibraryCheck(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        temporary = tempfile.TemporaryDirectory(prefix="sxng-state-library-")
        cls.addClassCleanup(temporary.cleanup)
        root = Path(temporary.name)
        kit = Path(__file__).resolve().parent
        shutil.copyfile(ENGINE / "Cargo.lock", root / "Cargo.lock")
        shutil.copyfile(ENGINE / "rust-toolchain.toml", root / "rust-toolchain.toml")
        binaries = "".join(
            f"[[bin]]\nname = \"{name}\"\npath = {json.dumps(str(kit / name) + '.rs')}\n\n" for name in ("cache", "space"))
        (root / "Cargo.toml").write_text(
            "[workspace]\n\n[package]\nname = \"sxng-state-check\"\nversion = \"0.0.0\"\nedition = \"2024\"\n"
            "publish = false\nautobins = false\n\n" + binaries +
            "[dependencies]\nserde_json = \"1\"\nsxng-engine = { path = " + json.dumps(str(ENGINE)) + " }\n",
            encoding="utf-8")
        cls.target = kit / "target"
        subprocess.run([cargo(), "build", "--release", "--target-dir", cls.target], cwd=root, check=True, timeout=600)

    def check(self, name):
        result = subprocess.run([self.target / f"release/{name}.exe"], capture_output=True, encoding="utf-8",
                                errors="replace", timeout=300, check=False)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        print(result.stdout, flush=True)

    def test_cache_concurrency_damage_and_failed_publication(self):
        self.check("cache")

    def test_installation_space_ownership_and_interruption(self):
        self.check("space")


class SessionStateCheck(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        temporary = tempfile.TemporaryDirectory(prefix="sxng-state-")
        cls.addClassCleanup(temporary.cleanup)
        cls.root = Path(temporary.name)
        kit = load_guest_kit()
        cls.source = kit.build_guest(
            cls.root, "guest.exe", kit.msvc_environment(), source=kit.EXE_SOURCE, dll=False)

    def setUp(self):
        temporary = tempfile.TemporaryDirectory(prefix="case-", dir=self.root)
        self.addCleanup(temporary.cleanup)
        self.case = Path(temporary.name)
        self.data = self.case / "data with space"
        self.data.mkdir()
        self.image = self.case / "café guest.exe"
        shutil.copyfile(self.source, self.image)

    def space(self, installation=FIRST):
        return self.data / "installations" / installation

    def command(self, operation, installation=FIRST, *extra, image=None):
        return [RUNNER, operation, image or self.image, "--data-dir", self.data,
                "--installation", installation, *extra]

    def execute(self, arguments, variant=None):
        env = dict(os.environ)
        env.pop("SXNG_LAB_VARIANT", None)
        if variant:
            env["SXNG_LAB_VARIANT"] = variant
        return subprocess.run(arguments, capture_output=True, encoding="utf-8", timeout=30, env=env, check=False)

    def accepted(self, *arguments, **options):
        result = self.execute(self.command(*arguments, **options))
        self.assertEqual(result.returncode, 0, (result.stdout, result.stderr))
        self.assertEqual(result.stderr, "")
        report = json.loads(result.stdout)
        self.assertEqual(report["schemaVersion"], 1)
        return report

    def rejected(self, code, phase, *arguments, **options):
        result = self.execute(self.command(*arguments, **options))
        self.assertEqual(result.returncode, code, (result.stdout, result.stderr))
        self.assertEqual(result.stdout, "")
        diagnostic = json.loads(result.stderr)
        self.assertEqual(diagnostic["phase"], phase, diagnostic)
        return diagnostic["message"]

    def seed(self, installation, payload):
        self.accepted("session", installation)
        (self.space(installation) / "saves/seed.bin").write_bytes(payload)

    def update_title(self):
        with self.image.open("ab") as image:
            image.write(b"synthetic title update")

    def test_s01_two_installations_keep_distinct_spaces(self):
        payloads = {FIRST: b"save A", SECOND: b"save B\0\xff"}
        for installation, payload in payloads.items():
            self.seed(installation, payload)
        with ThreadPoolExecutor(max_workers=2) as workers:
            reports = list(workers.map(lambda installation: self.accepted("run", installation), payloads))
        for (installation, payload), report in zip(payloads.items(), reports):
            self.assertEqual(report["guestExitCode"], 7)
            self.assertEqual(report["session"]["installationId"], installation)
            self.assertEqual((self.space(installation) / "saves/result.bin").read_bytes(), payload)
            for name in ("root", "saves", "cache", "logs"):
                path = Path(report["session"]["paths"][name])
                self.assertTrue(path.is_dir())
                expected = self.space(installation) if name == "root" else self.space(installation) / name
                self.assertTrue(path.samefile(expected))
        self.assertEqual({path.name for path in (self.data / "installations").iterdir()}, set(payloads))

    def test_s02_title_update_keeps_saves_settings_and_cache(self):
        self.seed(FIRST, b"earlier save")
        first = self.accepted("run")["session"]
        self.assertEqual(first["buildChange"]["kind"], "unchanged")
        space = self.space()
        (space / "settings.json").write_text('{"schemaVersion":1,"values":{"sessionTimeoutMs":9000}}', encoding="utf-8")
        (space / "cache/keep.bin").write_bytes(b"conversion")
        kept = {name: tree(space / name) for name in ("saves", "cache")}
        settings = (space / "settings.json").read_bytes()

        self.update_title()
        updated = self.accepted("session")["session"]
        self.assertEqual(updated["buildChange"]["kind"], "updated")
        self.assertEqual(updated["buildChange"]["previous"], first["build"])
        self.assertEqual(updated["build"]["sha256"], hashlib.sha256(self.image.read_bytes()).hexdigest())
        self.assertEqual(updated["build"]["size"], self.image.stat().st_size)
        self.assertEqual({name: tree(space / name) for name in kept}, kept)
        self.assertEqual((space / "settings.json").read_bytes(), settings)
        self.assertEqual(self.accepted("session")["session"]["buildChange"]["kind"], "unchanged")

    def test_s03_record_is_versioned_and_preserved(self):
        first = self.accepted("session")["session"]
        self.assertEqual(first["buildChange"]["kind"], "first")
        record = self.space() / "installation.json"
        document = json.loads(record.read_bytes())
        self.assertEqual(document, {"schemaVersion": 1, "installationId": FIRST, "build": first["build"]})
        written = record.stat().st_mtime_ns
        self.accepted("session")
        self.assertEqual(record.stat().st_mtime_ns, written)
        for content in (
            b"", b"{", b"[]", b"\xff\xfe",
            json.dumps({**document, "schemaVersion": 2, "extra": True}).encode(),
            json.dumps({**document, "installationId": SECOND}).encode(),
            json.dumps({**document, "build": {"sha256": "00", "size": 1}}).encode(),
            b" " * (1 << 20),
        ):
            with self.subTest(content=content[:40]):
                record.write_bytes(content)
                self.rejected(6, "state", "session")
                self.assertEqual(record.read_bytes(), content)

    def test_s04_second_session_is_busy_until_the_first_ends(self):
        self.seed(FIRST, b"exclusive")
        env = {**os.environ, "SXNG_LAB_VARIANT": "stall"}
        with subprocess.Popen(
            self.command("run", FIRST, "--set", "sessionTimeoutMs=60000"),
            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, env=env,
        ) as holder:
            try:
                deadline = time.monotonic() + 15
                while not (self.space() / "saves/pid.bin").exists():
                    self.assertLess(time.monotonic(), deadline, "the first session did not start")
                    time.sleep(0.02)
                self.rejected(13, "busy", "session")
                self.accepted("session", SECOND)
            finally:
                holder.kill()
                holder.wait(timeout=15)
        self.accepted("session")

    def test_s05_settings_layers_record_their_origin(self):
        defaults = self.accepted("session")["session"]["config"]
        self.assertEqual(defaults["cacheMode"]["value"], "readWrite")
        self.assertEqual(defaults["sessionTimeoutMs"]["value"], 8000)
        self.assertEqual({defaults[key]["origin"] for key in ("cacheMode", "sessionTimeoutMs")}, {"default"})
        settings = self.space() / "settings.json"
        settings.write_text(json.dumps({"schemaVersion": 1, "values": {
            "cacheMode": "readOnly", "sessionTimeoutMs": 12, "unknown": 1}}), encoding="utf-8")
        original = settings.read_bytes()
        config = self.accepted("session")["session"]["config"]
        self.assertEqual((config["cacheMode"]["value"], config["cacheMode"]["origin"]), ("readOnly", "installation"))
        self.assertEqual((config["sessionTimeoutMs"]["value"], config["sessionTimeoutMs"]["origin"]), (8000, "default"))
        self.assertTrue(config["sessionTimeoutMs"]["fallback"])
        self.assertEqual(config["ignored"], ["unknown"])
        config = self.accepted("session", FIRST, "--set", "cacheMode=off", "--set", "sessionTimeoutMs=9000")["session"]["config"]
        self.assertEqual((config["cacheMode"]["value"], config["cacheMode"]["origin"]), ("off", "commandLine"))
        self.assertEqual((config["sessionTimeoutMs"]["value"], config["sessionTimeoutMs"]["origin"]), (9000, "commandLine"))
        self.assertEqual(settings.read_bytes(), original)
        for value in ("8000", 8000.5, -1, 999, 600001, None, True, [8000], 1e300):
            with self.subTest(value=value):
                settings.write_text(json.dumps({"schemaVersion": 1, "values": {"sessionTimeoutMs": value}}), encoding="utf-8")
                config = self.accepted("session")["session"]["config"]["sessionTimeoutMs"]
                self.assertEqual((config["value"], config["origin"]), (8000, "default"))
                self.assertTrue(config["fallback"])

    def test_s06_unreadable_settings_stop_the_session(self):
        self.accepted("session")
        settings = self.space() / "settings.json"
        for content in (b"", b"{", b"[]", b'{"schemaVersion":2,"values":{}}', b'{"values":{}}',
                        b'{"schemaVersion":1,"values":[]}', b" " * (1 << 20)):
            with self.subTest(content=content[:40]):
                settings.write_bytes(content)
                self.rejected(6, "settings", "session")
                self.assertEqual(settings.read_bytes(), content)

    def test_s07_arguments_fail_before_touching_disk(self):
        for installation, extra in (
            ("00000000-0000-0000-0000-000000000000", ()), ("../escape", ()), ("{" + FIRST + "}", ()), ("", ()),
            (FIRST.replace("-", ""), ()), (FIRST, ("--set", "unknown=1")), (FIRST, ("--set", "cacheMode")),
            (FIRST, ("--set", "sessionTimeoutMs=999")), (FIRST, ("--set",)), (FIRST, ("--state-dir", self.data)),
            (FIRST, ("--set", "cacheMode=off", "--set", "cacheMode=off")), (FIRST, ("--installation", SECOND)),
        ):
            with self.subTest(installation=installation, extra=extra):
                self.rejected(2, "arguments", "run", installation, *extra)
        self.rejected(2, "arguments", "session", FIRST, "--trace")
        self.assertEqual(list(self.data.iterdir()), [])

    def test_s08_rejected_images_and_roots_create_no_space(self):
        broken = self.case / "broken.exe"
        broken.write_bytes(self.image.read_bytes()[:0x100])
        result = self.execute(self.command("session", image=broken))
        self.assertEqual(result.returncode, 5, result.stderr)
        self.assertEqual(list(self.data.iterdir()), [])
        self.data.rmdir()
        self.rejected(6, "state", "session")
        self.data.write_bytes(b"a file")
        self.rejected(6, "state", "session")
        self.assertEqual(self.data.read_bytes(), b"a file")

    def test_s09_junctions_inside_the_space_are_rejected(self):
        outside = self.case / "outside"
        outside.mkdir()
        self.accepted("session")
        for target in (self.space() / "saves", self.space() / "cache", self.space(), self.data / "installations"):
            with self.subTest(target=target.name):
                shutil.rmtree(target)
                subprocess.run(["cmd", "/d", "/c", "mklink", "/J", target, outside],
                               check=True, capture_output=True, timeout=15)
                self.rejected(6, "state", "session")
                self.assertEqual(list(outside.iterdir()), [])
                target.rmdir()

    def test_s10_catalog_matches_the_guest_contract(self):
        services = self.accepted("session")["session"]["services"]
        self.assertEqual([(service["name"], service["bit"], service["transports"]) for service in services], [
            ("clock", 0, ["module", "process"]), ("threads", 1, ["module"]), ("files", 2, ["module", "process"])])
        self.seed(FIRST, b"catalog")
        result = self.execute(self.command("run"), variant="unknown-service")
        self.assertEqual(result.returncode, 8, result.stderr)
        self.assertIn("0x0000000000000002 (threads)", json.loads(result.stderr)["message"])

    def test_s11_configured_deadline_applies_to_the_guest(self):
        self.seed(FIRST, b"deadline")
        started = time.monotonic()
        result = self.execute(self.command("run", FIRST, "--set", "sessionTimeoutMs=1000"), variant="stall")
        self.assertEqual(result.returncode, 11, result.stderr)
        self.assertLess(time.monotonic() - started, 6)
        self.accepted("session")

    def test_s14_sessions_without_a_deadline_last_until_the_guest_ends(self):
        self.seed(FIRST, b"unlimited")
        settings = self.space() / "settings.json"
        self.accepted("session")
        settings.write_text(json.dumps({"schemaVersion": 1, "values": {"sessionTimeoutMs": 0}}), encoding="utf-8")
        config = self.accepted("run")["session"]["config"]["sessionTimeoutMs"]
        self.assertEqual((config["value"], config["origin"]), (0, "installation"))
        self.assertNotIn("fallback", config)
        env = {**os.environ, "SXNG_LAB_VARIANT": "stall"}
        with subprocess.Popen(
            self.command("run", FIRST, "--set", "sessionTimeoutMs=0"),
            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, env=env,
        ) as holder:
            try:
                with self.assertRaises(subprocess.TimeoutExpired):
                    holder.wait(timeout=9.5)
            finally:
                holder.kill()
                holder.wait(timeout=15)
        self.accepted("session")

    def test_s12_unusable_cache_does_not_stop_the_session(self):
        self.seed(FIRST, b"cache")
        shutil.rmtree(self.space() / "cache/v1")
        (self.space() / "cache/v1").write_bytes(b"not a directory")
        report = self.accepted("run")
        self.assertEqual(report["guestExitCode"], 7)
        self.assertTrue(report["session"]["cacheError"])
        self.assertEqual((self.space() / "cache/v1").read_bytes(), b"not a directory")

    def test_s13_rejected_settings_do_not_consume_a_build_change(self):
        self.seed(FIRST, b"kept")
        initial = self.accepted("session")["session"]
        record = self.space() / "installation.json"
        previous = record.read_bytes()
        settings = self.space() / "settings.json"
        settings.write_text("{", encoding="utf-8")
        self.update_title()
        self.rejected(6, "settings", "session")
        self.assertEqual(record.read_bytes(), previous)
        self.assertEqual((self.space() / "saves/seed.bin").read_bytes(), b"kept")
        settings.write_text('{"schemaVersion":1,"values":{}}', encoding="utf-8")
        updated = self.accepted("session")["session"]
        self.assertEqual(updated["buildChange"], {"kind": "updated", "previous": initial["build"]})
        self.assertEqual(updated["build"]["sha256"], hashlib.sha256(self.image.read_bytes()).hexdigest())
        self.assertEqual(self.accepted("session")["session"]["buildChange"]["kind"], "unchanged")

        fresh = self.space(SECOND)
        fresh.mkdir()
        fresh_settings = fresh / "settings.json"
        fresh_settings.write_text("{", encoding="utf-8")
        self.rejected(6, "settings", "session", SECOND)
        self.assertFalse((fresh / "installation.json").exists())
        fresh_settings.write_text('{"schemaVersion":1,"values":{}}', encoding="utf-8")
        self.assertEqual(self.accepted("session", SECOND)["session"]["buildChange"]["kind"], "first")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("runner", type=Path)
    parser.add_argument("--engine", type=Path, required=True)
    options = parser.parse_args()
    RUNNER = options.runner.resolve(strict=True)
    ENGINE = options.engine.resolve(strict=True)
    unittest.main(argv=[__file__], verbosity=2)
