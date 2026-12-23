import argparse
import hashlib
import json
from pathlib import Path
import shutil
import struct
import subprocess
import tempfile
import unittest


OPTIONAL = 0x98
DIRECTORIES = OPTIONAL + 112
SECTIONS = OPTIONAL + 240
IMPORTS = 0x400
RUNNER = None
RUSTUP = None


def image(with_tls=False):
    data = bytearray(0x600)
    struct.pack_into("<2s", data, 0, b"MZ")
    struct.pack_into("<I", data, 0x3C, 0x80)
    struct.pack_into("<4sHHIIIHH", data, 0x80, b"PE\0\0", 0x8664, 2, 0, 0, 0, 240, 0x22)
    struct.pack_into("<H", data, OPTIONAL, 0x20B)
    struct.pack_into("<I", data, OPTIONAL + 16, 0x1000)
    struct.pack_into("<QII", data, OPTIONAL + 24, 0x140000000, 0x1000, 0x200)
    struct.pack_into("<II", data, OPTIONAL + 56, 0x3000, 0x200)
    struct.pack_into("<H", data, OPTIONAL + 68, 3)
    struct.pack_into("<I", data, OPTIONAL + 108, 16)
    struct.pack_into("<II", data, DIRECTORIES + 8, 0x2000, 60)
    if with_tls:
        struct.pack_into("<II", data, DIRECTORIES + 9 * 8, 0x2100, 40)
    struct.pack_into("<8sIIII12xI", data, SECTIONS, b".text", 3, 0x1000, 0x200, 0x200, 0x60000020)
    struct.pack_into("<8sIIII12xI", data, SECTIONS + 40, b".rdata", 0x300, 0x2000, 0x200, 0x400, 0x40000040)
    data[0x200:0x203] = b"\x31\xc0\xc3"
    struct.pack_into("<IIIII", data, IMPORTS, 0x2080, 0, 0, 0x2060, 0x20A0)
    struct.pack_into("<IIIII", data, IMPORTS + 20, 0x2090, 0, 0, 0x2070, 0x20B0)
    data[0x460:0x46D] = b"KERNEL32.dll\0"
    data[0x470:0x47B] = b"sxngio.dll\0"
    return data


class InspectionCheck(unittest.TestCase):
    def setUp(self):
        self.addCleanup((root := tempfile.TemporaryDirectory(prefix="sxng-pe-")).cleanup)
        self.root = Path(root.name)
        self.fixture = self.root / "guest café 1.exe"

    def invoke(self, *arguments):
        return subprocess.run([RUNNER, *arguments], capture_output=True, encoding="utf-8", timeout=15, check=False)

    def inspect(self, data=None, code=0, phase=None):
        if data is not None:
            self.fixture.write_bytes(data)
        result = self.invoke("inspect", self.fixture)
        self.assertEqual(result.returncode, code, result.stderr)
        if code == 0:
            self.assertEqual(result.stderr, "")
            report = json.loads(result.stdout)
        else:
            self.assertEqual(result.stdout, "")
            report = json.loads(result.stderr)
            self.assertEqual(report["phase"], phase)
            self.assertTrue(report["message"])
        self.assertEqual(report["schemaVersion"], 1)
        return report

    def test_l01_linked_guest(self):
        guest = Path(__file__).with_name("guest.rs")
        subprocess.run([
            RUSTUP, "run", "1.98.1", "rustc", "--edition=2024", "--target=x86_64-pc-windows-msvc",
            "-Cpanic=abort", "-Copt-level=1", "-Clink-arg=/ENTRY:sxng_guest_entry",
            "-Clink-arg=/SUBSYSTEM:CONSOLE", "-o", self.fixture, guest,
        ], check=True, timeout=60, cwd=self.root)
        digest = hashlib.file_digest
        with self.fixture.open("rb") as file:
            before = digest(file, "sha256").hexdigest()
        report = self.inspect()
        self.assertEqual(report["architecture"], "x86_64")
        self.assertFalse(report["hasTls"])
        self.assertEqual([name.lower() for name in report["imports"]], ["kernel32.dll"])
        text = next(section for section in report["sections"] if section["name"] == ".text")
        self.assertTrue(text["characteristics"] & 0x20000000)
        self.assertLessEqual(text["virtualAddress"], report["entryPointRva"])
        self.assertLess(report["entryPointRva"], text["virtualAddress"] + text["rawSize"])
        with self.fixture.open("rb") as file:
            self.assertEqual(digest(file, "sha256").hexdigest(), before)

    def test_l01_exact_metadata_and_tls(self):
        data = image(with_tls=True)
        self.assertEqual(self.inspect(data), {
            "schemaVersion": 1,
            "architecture": "x86_64",
            "entryPointRva": 0x1000,
            "sections": [
                {"name": ".text", "virtualAddress": 0x1000, "virtualSize": 3,
                 "rawOffset": 0x200, "rawSize": 0x200, "characteristics": 0x60000020},
                {"name": ".rdata", "virtualAddress": 0x2000, "virtualSize": 0x300,
                 "rawOffset": 0x400, "rawSize": 0x200, "characteristics": 0x40000040},
            ],
            "imports": ["KERNEL32.dll", "sxngio.dll"],
            "hasTls": True,
        })
        self.assertEqual(self.fixture.read_bytes(), data)

    def test_l01_missing_imports_and_tls(self):
        data = image()
        struct.pack_into("<I", data, OPTIONAL + 108, 0)
        report = self.inspect(data)
        self.assertEqual(report["imports"], [])
        self.assertFalse(report["hasTls"])

    def test_l02_truncated_headers_and_raw_sections(self):
        self.inspect(image()[:63], 5, "headers")
        self.inspect(image()[:0x176], 5, "headers")
        self.inspect(image()[:-1], 5, "sections")

    def test_l02_unsupported_machine_and_invalid_optional_header(self):
        data = image()
        struct.pack_into("<H", data, 0x84, 0xAA64)
        self.inspect(data, 4, "headers")
        struct.pack_into("<H", data, 0x84, 0x8664)
        struct.pack_into("<H", data, OPTIONAL, 0x010B)
        self.inspect(data, 5, "headers")
        struct.pack_into("<H", data, OPTIONAL, 0x020B)
        struct.pack_into("<I", data, OPTIONAL + 108, 0xFFFFFFFF)
        self.inspect(data, 5, "headers")

    def test_l02_corrupt_section_mapping_and_entry(self):
        for offset, value, phase in [
            (SECTIONS + 40 + 20, 0x200, "sections"),
            (SECTIONS + 40 + 12, 0x1000, "sections"),
            (SECTIONS + 40 + 12, 0xFFFFFE00, "sections"),
            (OPTIONAL + 16, 0x2000, "entry"),
        ]:
            with self.subTest(offset=offset, value=value):
                data = image()
                struct.pack_into("<I", data, offset, value)
                self.inspect(data, 5, phase)

    def test_l02_corrupt_imports_and_tls(self):
        for offset, value, phase in [
            (DIRECTORIES + 8 + 4, 40, "imports"),
            (DIRECTORIES + 8, 0xFFFFFFFF, "imports"),
            (IMPORTS + 12, 0x2200, "imports"),
            (DIRECTORIES + 9 * 8, 0x21FF, "tls"),
            (DIRECTORIES + 9 * 8 + 4, 39, "tls"),
        ]:
            with self.subTest(offset=offset, value=value):
                data = image(with_tls=True)
                struct.pack_into("<I", data, offset, value)
                self.inspect(data, 5, phase)
        data = image()
        data[0x460:0x560] = b"A" * 256
        self.inspect(data, 5, "imports")

    def test_missing_image_usage_and_run(self):
        self.inspect(code=3, phase="open")
        for args in [(), ("inspect",), ("inspect", self.fixture, "extra"), ("run", self.fixture)]:
            with self.subTest(args=args):
                result = self.invoke(*args)
                self.assertEqual(result.returncode, 2)
                self.assertEqual(json.loads(result.stderr)["phase"], "arguments")
                self.assertEqual(result.stdout, "")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("runner", type=Path)
    parser.add_argument("--rustup", default=shutil.which("rustup") or Path.home() / ".cargo/bin/rustup.exe")
    options = parser.parse_args()
    RUNNER = options.runner.resolve(strict=True)
    RUSTUP = options.rustup
    unittest.main(argv=[__file__], verbosity=2)
