import argparse
import hashlib
import json
import os
import random
import shutil
import struct
import subprocess
import tempfile
import time
import unittest
from pathlib import Path

ENGINE = None
MAGIC = b"SXNGSAVE"
MAX_CONTAINER_BYTES = 64 * 1024 * 1024


def cargo():
    return shutil.which("cargo.exe") or str(Path(os.environ["USERPROFILE"]) / ".cargo/bin/cargo.exe")


def encode(blobs, version=1):
    body = MAGIC + struct.pack("<II", version, len(blobs))
    for name, data in blobs.items():
        name = name.encode()
        body += struct.pack("<II", len(name), len(data)) + name + data
    return body + hashlib.sha256(body).digest()


def tree(root):
    return {str(path.relative_to(root)): path.read_bytes() for path in root.rglob("*") if path.is_file()}


class Store:
    def __init__(self, driver, root):
        self.process = subprocess.Popen([driver, root], stdin=subprocess.PIPE, stdout=subprocess.PIPE, encoding="utf-8")
        self.opened = json.loads(self.process.stdout.readline())

    def __enter__(self):
        return self

    def __exit__(self, *_):
        self.process.stdin.close()
        self.process.wait(timeout=30)
        self.process.stdout.close()

    def call(self, operation, container="slot", **fields):
        self.process.stdin.write(json.dumps({"op": operation, "container": container, **fields}) + "\n")
        self.process.stdin.flush()
        return json.loads(self.process.stdout.readline())

    def commit(self, blobs, container="slot", delete=()):
        put = {name: data.hex() for name, data in blobs.items()}
        return self.call("commit", container, put=put, delete=list(delete))

    def blobs(self, container="slot"):
        return {name: bytes.fromhex(data) for name, data in self.call("load", container)["blobs"].items()}


class SavesCheck(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        temporary = tempfile.TemporaryDirectory(prefix="sxng-saves-build-")
        cls.addClassCleanup(temporary.cleanup)
        root, kit = Path(temporary.name), Path(__file__).resolve().parent
        shutil.copyfile(ENGINE / "Cargo.lock", root / "Cargo.lock")
        shutil.copyfile(ENGINE / "rust-toolchain.toml", root / "rust-toolchain.toml")
        (root / "Cargo.toml").write_text(
            '[workspace]\n\n[package]\nname = "sxng-saves-check"\nversion = "0.0.0"\nedition = "2024"\npublish = false\n\n'
            f'[[bin]]\nname = "driver"\npath = {json.dumps(str(kit / "driver.rs"))}\n\n[dependencies]\nserde_json = "1"\n'
            f'sxng-saves = {{ path = {json.dumps(str(ENGINE / "compat/saves"))} }}\n', encoding="utf-8")
        target = kit / "target"
        subprocess.run([cargo(), "build", "--release", "--target-dir", target], cwd=root, check=True, timeout=600)
        cls.driver = target / "release/driver.exe"

    def setUp(self):
        temporary = tempfile.TemporaryDirectory(prefix="sxng-saves-")
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name) / "session"
        self.root.mkdir()
        self.slot = self.root / ".containers/c-slot"

    def store(self, root=None):
        return Store(self.driver, root or self.root)

    def revision(self, number):
        return self.slot / f"{number:016x}.save"

    def test_save_close_and_reload(self):
        blobs = {"header": b"\x01\x02", "empty": b"", "título": bytes(range(256)) * 4096}
        with self.store() as store:
            self.assertIsNone(store.call("load"))
            self.assertEqual(store.commit(blobs), {"revision": 1, "damaged": None})
        self.assertEqual(self.revision(1).read_bytes(), encode(dict(sorted(blobs.items(), key=lambda item: item[0].encode()))))
        with self.store() as store:
            self.assertEqual(store.blobs(), blobs)
            self.assertEqual(store.commit({"header": b"\x03"}, delete=["empty", "absent"])["revision"], 2)
        with self.store() as store:
            self.assertEqual(store.blobs(), {"header": b"\x03", "título": blobs["título"]})

    def test_container_names_are_distinct_and_contained(self):
        names = ["slot", "Slot", "con", "..", "a/b", "a\\b", "x:y", "ends.", "日本", "%41", "A", "n" * 64]
        with self.store() as store:
            for name in names:
                self.assertEqual(store.commit({"name": name.encode()}, name)["revision"], 1, name)
        with self.store() as store:
            self.assertEqual(sorted(store.call("list")["containers"]), sorted(names))
            for name in names:
                self.assertEqual(store.blobs(name), {"name": name.encode()})
            for name in ("", "n" * 65, "nul\0"):
                self.assertEqual(store.commit({}, name)["error"], "name")
                self.assertEqual(store.commit({name: b""})["error"], "name")
        self.assertEqual([path.name for path in self.root.iterdir()], [".containers"])

    def test_limits_preserve_the_committed_revision(self):
        with self.store() as store:
            store.commit({"kept": b"1"})
            before = tree(self.slot)
            for fill in ({"large": MAX_CONTAINER_BYTES}, {f"blob-{index}": 0 for index in range(1024)}):
                self.assertEqual(store.call("commit", fill=fill)["error"], "limit")
                self.assertEqual(tree(self.slot), before)
            self.assertEqual(store.call("commit", fill={"large": MAX_CONTAINER_BYTES - 1})["revision"], 2)
            self.assertEqual(store.commit({}, delete=["large"])["revision"], 3)
            self.assertEqual(store.blobs(), {"kept": b"1"})

    def test_denied_write_preserves_data_and_can_be_retried(self):
        def icacls(*arguments):
            subprocess.run(["icacls", self.slot, *arguments], check=True, stdout=subprocess.DEVNULL)

        with self.store() as store:
            store.commit({"value": b"committed"})
            before = tree(self.slot)
            icacls("/deny", "*S-1-1-0:(WD)")
            try:
                failed = store.commit({"value": b"next"})
                self.assertEqual(failed["error"], "io", failed)
                self.assertEqual(store.blobs(), {"value": b"committed"})
            finally:
                icacls("/remove:d", "*S-1-1-0")
            self.assertEqual(tree(self.slot), before)
            self.assertEqual(store.call("retry")["revision"], 2)
            self.assertEqual(store.blobs(), {"value": b"next"})

    def test_blocked_publication_preserves_data_and_can_be_retried(self):
        with self.store() as store:
            store.commit({"value": b"committed"})
            blocker = self.slot / "pending.tmp"
            blocker.mkdir()
            (blocker / "file").write_bytes(b"x")
            self.assertEqual(store.commit({"value": b"next"})["error"], "io")
            self.assertEqual(store.blobs(), {"value": b"committed"})
            shutil.rmtree(blocker)
            blocker.write_bytes(b"interrupted")
            self.assertEqual(store.call("retry")["revision"], 2)
            self.assertFalse(blocker.exists())

    def test_damaged_revision_falls_back_to_the_previous_one(self):
        with self.store() as store:
            store.commit({"value": b"one"})
            store.commit({"value": b"two"})
        intact = self.revision(2).read_bytes()
        variants = [intact[:length] for length in range(len(intact))] + [intact + b"\0"]
        variants += [intact[:at] + bytes([intact[at] ^ 0x10]) + intact[at + 1:] for at in range(len(intact))]
        with self.store() as store:
            for variant in variants:
                self.revision(2).write_bytes(variant)
                loaded = store.call("load")
                self.assertEqual((loaded["revision"], loaded["damaged"]), (1, 2))
                self.assertEqual(loaded["blobs"], {"value": b"one".hex()})
            self.assertEqual(self.revision(2).read_bytes(), variants[-1])
            self.assertEqual(store.commit({"other": b"three"}), {"revision": 3, "damaged": 2})
            self.assertEqual(sorted(tree(self.slot)), [self.revision(1).name, self.revision(3).name])
            self.assertEqual(store.blobs(), {"value": b"one", "other": b"three"})
        print(f"{len(variants)} damaged variants rejected", flush=True)

    def test_unusable_container_is_preserved_until_removed(self):
        with self.store() as store:
            store.commit({"value": b"one"})
            self.revision(1).write_bytes(b"garbage")
            before = tree(self.slot)
            self.assertEqual(store.call("load")["error"], "damaged")
            self.assertEqual(store.commit({"value": b"two"})["error"], "damaged")
            self.assertEqual(tree(self.slot), before)
            self.assertEqual(store.call("remove"), {"removed": True})
            self.assertEqual(store.call("remove"), {"removed": False})
            self.assertEqual(store.commit({"value": b"two"})["revision"], 1)

    def test_newer_format_is_refused_and_preserved(self):
        with self.store() as store:
            store.commit({"value": b"one"})
            self.revision(2).write_bytes(encode({"value": b"future"}, version=2))
            before = tree(self.slot)
            self.assertEqual(store.call("load")["error"], "unsupported")
            self.assertEqual(store.commit({"value": b"two"})["error"], "unsupported")
            self.assertEqual(tree(self.slot), before)

    def test_unreadable_revision_is_not_treated_as_damaged(self):
        with self.store() as store:
            store.commit({"value": b"one"})
            store.commit({"value": b"two"})
            before = tree(self.slot)
            holder = subprocess.Popen(
                ["powershell", "-NoProfile", "-Command",
                 f"$f=[IO.File]::Open('{self.revision(2)}','Open','Read','None'); 'held'; [Console]::In.ReadLine() | Out-Null"],
                stdin=subprocess.PIPE, stdout=subprocess.PIPE, encoding="utf-8")
            self.assertEqual(holder.stdout.readline().strip(), "held")
            self.assertEqual(store.call("load")["error"], "io")
            self.assertEqual(store.commit({"value": b"three"})["error"], "io")
            holder.communicate("\n", timeout=30)
            self.assertEqual(tree(self.slot), before)
            self.assertEqual(store.blobs(), {"value": b"two"})

    def test_interrupted_writers_leave_a_coherent_revision(self):
        generator, acknowledged, interrupted = random.Random(24), 0, 0
        for _ in range(40):
            process = subprocess.Popen([self.driver, self.root, "churn"], stdout=subprocess.PIPE, encoding="utf-8")
            self.assertEqual(json.loads(process.stdout.readline()), {"open": True})
            time.sleep(generator.uniform(0.01, 0.08))
            process.kill()
            lines = process.communicate(timeout=30)[0].splitlines(keepends=True)
            acknowledged = max([acknowledged, *(int(line) for line in lines if line.endswith("\n"))])
            interrupted += (self.slot / "pending.tmp").exists()
            with self.store() as store:
                loaded = store.call("load")
            if loaded is None:
                self.assertEqual(acknowledged, 0)
                continue
            self.assertIsNone(loaded["damaged"])
            self.assertGreaterEqual(loaded["revision"], acknowledged)
            expected = (struct.pack("<Q", loaded["revision"]) * 16 * 1024).hex()
            self.assertEqual(loaded["blobs"], {"first": expected, "second": expected})
        self.assertGreater(acknowledged, 0)
        print(f"40 writers terminated, {interrupted} during a write, {acknowledged} revisions acknowledged", flush=True)

    def test_simultaneous_commits_are_all_applied(self):
        with self.store() as store:
            store.call("race")
            loaded = store.call("load")
        self.assertEqual(loaded["revision"], 80)
        self.assertEqual(loaded["blobs"], {f"{w}-{r}": bytes([w, r]).hex() for w in range(8) for r in range(10)})
        self.assertEqual(len(tree(self.slot)), 2)

    def test_sessions_and_installations_are_isolated(self):
        source, other = self.root.parent / "content", self.root.parent / "other"
        for directory in (source, other):
            directory.mkdir()
        (source / "initial.bin").write_bytes(b"source")
        initial = (source / "initial.bin").stat().st_mtime_ns
        with self.store() as first, self.store(other) as second:
            with self.store() as rival:
                self.assertEqual(rival.opened["error"], "busy")
            first.commit({"value": (source / "initial.bin").read_bytes()})
            second.commit({"value": b"second"})
            first.commit({"value": b"first"})
            self.assertEqual(first.blobs(), {"value": b"first"})
            self.assertEqual(second.blobs(), {"value": b"second"})
        with self.store() as owner:
            owner.process.kill()
            owner.process.wait(timeout=30)
            with self.store() as successor:
                self.assertEqual(successor.blobs(), {"value": b"first"})
        self.assertEqual(tree(source), {"initial.bin": b"source"})
        self.assertEqual((source / "initial.bin").stat().st_mtime_ns, initial)

    def test_links_are_rejected_without_touching_their_target(self):
        outside = self.root.parent / "outside"
        outside.mkdir()
        (outside / f"{1:016x}.save").write_bytes(encode({"value": b"outside"}))
        before = tree(outside)

        def junction(link):
            subprocess.run(["cmd", "/c", "mklink", "/J", link, outside], check=True, stdout=subprocess.DEVNULL)

        with self.store() as store:
            junction(self.slot)
            for operation in ("load", "commit", "remove"):
                self.assertEqual(store.call(operation)["error"], "io")
        self.slot.rmdir()
        shutil.rmtree(self.root / ".containers")
        junction(self.root / ".containers")
        with self.store() as store:
            self.assertEqual(store.opened["error"], "io")
        self.assertEqual(tree(outside), before)
        (self.root / ".containers").rmdir()

    def test_interrupted_removal_is_finished_on_open(self):
        with self.store() as store:
            store.commit({"value": b"one"})
        self.slot.rename(self.slot.with_name("removed-0"))
        with self.store() as store:
            self.assertEqual(store.call("list"), {"containers": []})
        self.assertFalse(self.slot.with_name("removed-0").exists())

    def test_long_paths(self):
        root = self.root / ("d" * 120) / ("e" * 120)
        os.makedirs("\\\\?\\" + str(root))
        with self.store(root) as store:
            self.assertEqual(store.commit({"value": b"deep"}, "n" * 64)["revision"], 1)
        with self.store(root) as store:
            self.assertEqual(store.blobs("n" * 64), {"value": b"deep"})
        shutil.rmtree("\\\\?\\" + str(self.root / ("d" * 120)))


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--engine", type=Path, required=True)
    ENGINE = parser.parse_args().engine.resolve(strict=True)
    unittest.main(argv=[__file__], verbosity=2)
