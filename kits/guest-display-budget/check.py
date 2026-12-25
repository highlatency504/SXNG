import argparse
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack
import ctypes as c
from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "compat-abi"))
from check_abi import HR, INVALID_ARGUMENT, NOT_IMPLEMENTED, OUT, PTR, U32, U64, bind
from check_device import HeapProperties, exports, guid, make_device, method
from check_gpu_copy import AddressBufferDesc, BufferDesc, RESOURCE

TEXTURE2D = 3
RGBA8 = 28
ALLOW_DISPLAY = 8
COMMON_LAYOUT = 0
OUT_OF_MEMORY = c.c_int32(0x8007000E).value
DIRECTORY = None


class Snapshot(c.Structure):
    _fields_ = [("limit", U64), ("used", U64)]


def description(width=3840, height=2160):
    return AddressBufferDesc(TEXTURE2D, 0, width, height, 1, 1, RGBA8, 1, 0, 0, 0x300005)


class GuestDisplayBudget(unittest.TestCase):
    def setUp(self):
        self.stack = ExitStack()
        self.addCleanup(self.stack.close)
        modules, factory = exports(DIRECTORY)
        self.factory = factory
        self.configure = bind(modules[1], "SxngConfigureDisplayBudget", HR, PTR, U64)
        self.snapshot = bind(modules[1], "SxngGetDisplayBudget", HR, PTR, PTR)
        self.device = self.own(make_device(self.factory))

    def own(self, obj):
        self.stack.callback(lambda: self.drop(obj) if obj.value else None)
        return obj

    def drop(self, obj):
        remaining = method(obj, 2, U32)(obj)
        if not remaining:
            obj.value = None
        return remaining

    def budget(self, device=None, expected=0):
        out = Snapshot(1, 1)
        self.assertEqual(self.snapshot(self.device if device is None else device, c.byref(out)), expected)
        return out.limit, out.used

    def footprint(self, desc):
        report = Snapshot()
        native = BufferDesc.from_buffer_copy(desc)
        get_allocation = method(self.device, 25, PTR, PTR, U32, U32, PTR)
        self.assertEqual(get_allocation(c.byref(report), self.device, 0, 1, c.byref(native)),
                         c.addressof(report))
        self.assertGreater(report.limit, 0)
        return report.limit

    def create(self, device, desc, flags=ALLOW_DISPLAY):
        out = PTR(1)
        heap = HeapProperties(1, 0, 0, 1, 1)
        factory = method(device, 127, HR, PTR, U32, PTR, U32, PTR, PTR, U32, PTR, PTR, OUT)
        result = factory(device, c.byref(heap), flags, c.byref(desc), COMMON_LAYOUT,
                         None, None, 0, None, guid(RESOURCE), c.byref(out))
        return result, out

    def surface(self, desc, device=None, flags=ALLOW_DISPLAY):
        code, out = self.create(self.device if device is None else device, desc, flags)
        self.assertEqual(code, 0, f"display create returned 0x{code & 0xFFFFFFFF:08X}")
        self.assertTrue(out.value)
        return self.own(out)

    def rejected(self, desc, expected):
        code, out = self.create(self.device, desc)
        self.assertEqual(code, expected)
        self.assertIsNone(out.value)

    def test_published_surfaces_charge_the_reported_footprint_until_last_release(self):
        desc = description()
        charge = self.footprint(desc)
        self.assertEqual(charge, 0x01FE0000)
        limit = 64 << 20
        self.assertEqual(self.budget(expected=NOT_IMPLEMENTED), (0, 0))
        self.assertEqual(self.configure(self.device, 0), INVALID_ARGUMENT)
        self.assertEqual(self.configure(self.device, limit), 0)
        self.surface(desc, flags=0)
        self.assertEqual(self.budget(), (limit, 0))
        first = self.surface(desc)
        second = self.surface(desc)
        self.assertEqual(self.configure(self.device, limit), 0)
        self.assertEqual(self.configure(self.device, limit * 2), INVALID_ARGUMENT)
        self.assertEqual(self.budget(), (limit, 2 * charge))
        self.assertEqual(limit - 2 * charge, 256 << 10)
        self.rejected(desc, OUT_OF_MEMORY)
        self.assertEqual(self.budget(), (limit, 2 * charge))
        self.assertEqual(method(first, 1, U32)(first), 2)
        self.assertEqual(self.drop(first), 1)
        self.assertEqual(self.budget(), (limit, 2 * charge))
        self.assertEqual(self.drop(first), 0)
        self.assertEqual(self.budget(), (limit, charge))
        self.assertEqual(self.drop(second), 0)
        self.assertEqual(self.budget(), (limit, 0))

    def test_resize_and_failed_creation_leave_an_independent_device_unchanged(self):
        desc = description()
        resized = description(1920, 1080)
        charge, smaller = self.footprint(desc), self.footprint(resized)
        self.assertLess(smaller, charge)
        self.assertEqual(self.configure(self.device, charge), 0)
        other = self.own(make_device(self.factory))
        self.assertEqual(self.configure(other, smaller), 0)
        self.surface(resized, device=other)

        invalid = description()
        invalid.width = 0
        self.rejected(invalid, INVALID_ARGUMENT)
        self.assertEqual(self.budget(), (charge, 0))
        previous = self.surface(desc)
        self.rejected(resized, OUT_OF_MEMORY)
        self.drop(previous)
        self.surface(resized)
        self.assertEqual(self.budget(), (charge, smaller))
        self.assertEqual(self.budget(device=other), (smaller, smaller))

    def test_concurrent_allocations_share_capacity_without_overcommitting(self):
        desc = description(1920, 1080)
        charge = self.footprint(desc)
        self.assertEqual(self.configure(self.device, 2 * charge), 0)
        with ThreadPoolExecutor(max_workers=4) as threads:
            results = list(threads.map(lambda _: self.create(self.device, desc), range(4)))
        for code, out in results:
            if code == 0:
                self.own(out)
            else:
                self.assertIsNone(out.value)
        self.assertCountEqual([code for code, _ in results], [0, 0, OUT_OF_MEMORY, OUT_OF_MEMORY])
        self.assertEqual(self.budget(), (2 * charge, 2 * charge))

    def test_unconfigured_devices_keep_the_regular_display_path(self):
        desc = description(8, 4)
        self.surface(desc)
        self.assertEqual(self.budget(expected=NOT_IMPLEMENTED), (0, 0))
        self.assertEqual(self.configure(self.device, self.footprint(desc)), INVALID_ARGUMENT)


if __name__ == "__main__":
    arguments = argparse.ArgumentParser()
    arguments.add_argument("directory", type=Path)
    DIRECTORY = arguments.parse_args().directory.resolve(strict=True)
    unittest.main(argv=[__file__], verbosity=2)
