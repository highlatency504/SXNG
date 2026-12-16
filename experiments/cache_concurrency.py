"""Prueba de diseño con datos sintéticos y una caché temporal en disco."""

import os
import unittest
from concurrent.futures import Future, ThreadPoolExecutor
from pathlib import Path
from tempfile import TemporaryDirectory, mkstemp
from threading import Barrier, Lock


def publish(path, payload, install=os.link):
    descriptor, name = mkstemp(dir=path.parent)
    temporary = Path(name)
    try:
        with os.fdopen(descriptor, "wb") as staged:
            staged.write(payload)
        try:
            install(temporary, path)
        except OSError:
            try:
                matches = path.read_bytes() == payload
            except OSError:
                matches = False
            if not matches:
                raise
    finally:
        temporary.unlink(missing_ok=True)


class Conversions:
    def __init__(self):
        self.lock = Lock()
        self.in_flight = {}

    def after_miss(self, path, convert):
        with self.lock:
            flight = self.in_flight.get(path)
            owns_conversion = flight is None
            if owns_conversion:
                flight = Future()
                self.in_flight[path] = flight

        if not owns_conversion:
            return flight.result()

        try:
            if not path.is_file():
                publish(path, convert())
            flight.set_result(path)
            return path
        except BaseException as error:
            flight.set_exception(error)
            raise
        finally:
            with self.lock:
                del self.in_flight[path]


def without_coalescing(path, convert):
    publish(path, convert())
    return path


class CacheConcurrencyTests(unittest.TestCase):
    def setUp(self):
        directory = self.enterContext(TemporaryDirectory())
        self.root = Path(directory)

    def test_eight_simultaneous_misses(self):
        def replay(name, after_miss):
            path = self.root / name
            observed_miss = Barrier(8, timeout=5)
            counter_lock = Lock()
            conversions = 0

            def convert():
                nonlocal conversions
                with counter_lock:
                    conversions += 1
                return b"converted bytes"

            def request():
                if path.is_file():
                    return path.read_bytes()
                observed_miss.wait()
                return after_miss(path, convert).read_bytes()

            with ThreadPoolExecutor(max_workers=8) as pool:
                outputs = list(pool.map(lambda _: request(), range(8)))
            self.assertEqual(outputs, [b"converted bytes"] * 8)
            self.assertEqual(request(), b"converted bytes")
            return conversions

        baseline = replay("baseline", without_coalescing)
        candidate = replay("candidate", Conversions().after_miss)
        print(f"Conversiones con 8 solicitudes para la misma clave: {baseline} -> {candidate}")
        self.assertEqual((baseline, candidate), (8, 1))

    def test_different_keys_convert_in_parallel(self):
        cache = Conversions()
        inside_conversion = Barrier(2, timeout=5)

        def request(name):
            def convert():
                inside_conversion.wait()
                return name.encode()

            return cache.after_miss(self.root / name, convert).read_bytes()

        with ThreadPoolExecutor(max_workers=2) as pool:
            self.assertEqual(list(pool.map(request, ["one", "two"])), [b"one", b"two"])

    def test_conversion_failure_allows_retry(self):
        cache = Conversions()
        path = self.root / "retry"

        def fail():
            raise ValueError("synthetic conversion failure")

        with self.assertRaises(ValueError):
            cache.after_miss(path, fail)
        self.assertFalse(path.exists())
        self.assertEqual(cache.after_miss(path, lambda: b"retry").read_bytes(), b"retry")

    def test_publish_failure_accepts_only_identical_bytes(self):
        path = self.root / "race"

        def denied(temporary, destination):
            raise PermissionError("synthetic publication failure")

        path.write_bytes(b"valid")
        publish(path, b"valid", denied)
        with self.assertRaises(PermissionError):
            publish(path, b"different", denied)
        self.assertEqual(path.read_bytes(), b"valid")
        self.assertEqual(list(self.root.iterdir()), [path])


if __name__ == "__main__":
    unittest.main(verbosity=2)
