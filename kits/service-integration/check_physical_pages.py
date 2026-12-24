import argparse
from concurrent.futures import ThreadPoolExecutor
import ctypes as c
from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "compat-abi"))

import check_xmem as xmem

PAGE = xmem.PAGE_BYTES


def retention_functions():
    retain = xmem.bind("SxngRetainPhysicalPages", c.c_int32, xmem.PAGE_POINTER, c.c_size_t, c.POINTER(c.c_uint64))
    view = xmem.bind("SxngMapRetainedPhysicalPages", c.c_int32, c.c_uint64, c.POINTER(c.c_void_p))
    release = xmem.bind("SxngReleasePhysicalPages", c.c_int32, c.c_uint64)
    return retain, view, release


class PhysicalPageCheck(unittest.TestCase):
    def test_retained_pages_share_backing_in_request_order(self):
        retain, view, release = retention_functions()
        before = xmem.memory_statistics()
        first, second = xmem.physical_frames(6), xmem.physical_frames(6)
        order = [first[4], first[5], second[0], first[1], first[1], second[5]]
        pages = (c.c_size_t * len(order))(*order)
        guest = xmem.reserve_graphics(6)
        self.assertTrue(xmem.map_frames(guest, 6, first))
        for index in range(6):
            c.memset(guest + index * PAGE, 0x10 + index, PAGE)
        token, address, again = c.c_uint64(), c.c_void_p(), c.c_void_p()
        self.assertEqual(retain(pages, len(order), c.byref(token)), 0)
        c.memset(pages, 0xFF, c.sizeof(pages))
        self.assertEqual(view(token, c.byref(address)), 0)
        self.assertEqual(view(token, c.byref(again)), 0)
        self.assertEqual(address.value, again.value)
        seen = c.string_at(address.value, len(order) * PAGE)
        self.assertEqual([seen[index * PAGE] for index in range(6)], [0x14, 0x15, 0, 0x11, 0x11, 0])
        c.memset(address.value + PAGE - 8, 0x77, 16)
        self.assertEqual(c.string_at(guest + 5 * PAGE - 9, 18), b"\x14" + b"\x77" * 16 + b"\x15")
        self.assertEqual(xmem.memory_statistics().mapped_views, before.mapped_views + 1)
        self.assertEqual(release(token), 0)
        self.assertEqual(release(token), xmem.INVALID_ARGUMENT)
        self.assertTrue(xmem.map_frames(guest, 6))
        self.assertTrue(xmem.release_placeholder(guest, 6))
        xmem.release_frames(first)
        xmem.release_frames(second)
        after = xmem.memory_statistics()
        for field in ("held_physical_pages", "backing_sections", "mapped_views", "reservations"):
            self.assertEqual(getattr(after, field), getattr(before, field), field)

    def test_retained_pages_outlive_their_identifiers(self):
        retain, view, release = retention_functions()
        before, handles = xmem.memory_statistics(), xmem.handle_count()
        pages = xmem.physical_frames(8)
        token, address = c.c_uint64(), c.c_void_p()
        self.assertEqual(retain(pages, 3, c.byref(token)), 0)
        self.assertTrue(xmem.release_frames(pages))
        held = xmem.memory_statistics()
        self.assertEqual(held.live_physical_pages, before.live_physical_pages)
        self.assertEqual(held.held_physical_pages, before.held_physical_pages + 3)
        self.assertEqual(held.backing_sections, before.backing_sections + 1)
        rejected = c.c_uint64(99)
        self.assertEqual(retain(pages, 3, c.byref(rejected)), xmem.INVALID_ARGUMENT)
        self.assertEqual(rejected.value, 99)
        self.assertEqual(view(token, c.byref(address)), 0)
        c.memset(address.value, 0x3C, 3 * PAGE)
        self.assertEqual(c.string_at(address.value + 3 * PAGE - 1, 1), b"\x3c")
        self.assertEqual(release(token), 0)
        after = xmem.memory_statistics()
        self.assertEqual(after.held_physical_pages, before.held_physical_pages)
        self.assertEqual(after.backing_sections, before.backing_sections)
        self.assertEqual(xmem.handle_count(), handles)

    def test_retention_rejects_invalid_requests_without_output(self):
        retain, view, release = retention_functions()
        pages = xmem.physical_frames(2)
        token, address = c.c_uint64(7), c.c_void_p(7)
        unaligned = (c.c_size_t * 2)(pages[0], pages[1] + 1)
        for frames, count in ((None, 1), (pages, 0), (pages, 1 << 40), (unaligned, 2), ((c.c_size_t * 1)(0), 1),
                              ((c.c_size_t * 1)(pages[1] + 16), 1)):
            self.assertEqual(retain(frames, count, c.byref(token)), xmem.INVALID_ARGUMENT)
        self.assertEqual(retain(pages, 2, None), xmem.INVALID_ARGUMENT)
        self.assertEqual(view(1 << 60, c.byref(address)), xmem.INVALID_ARGUMENT)
        self.assertEqual((token.value, address.value), (7, 7))
        self.assertEqual(release(0), xmem.INVALID_ARGUMENT)
        xmem.release_frames(pages)

    def test_concurrent_retention_returns_all_backing(self):
        retain, view, release = retention_functions()
        before = xmem.memory_statistics()

        def cycle(seed):
            for turn in range(60):
                pages = xmem.physical_frames(5)
                order = (c.c_size_t * 5)(*(pages[(index * 2 + seed) % 5] for index in range(5)))
                token, address = c.c_uint64(), c.c_void_p()
                if retain(order, 5, c.byref(token)) or not xmem.release_frames(pages):
                    return False
                if view(token, c.byref(address)):
                    return False
                value = (seed * 60 + turn) % 251 + 1
                c.memset(address.value, value, 5 * PAGE)
                if c.string_at(address.value, 5 * PAGE) != bytes([value]) * (5 * PAGE):
                    return False
                if release(token):
                    return False
            return True

        with ThreadPoolExecutor(8) as pool:
            self.assertTrue(all(pool.map(cycle, range(8))))
        after = xmem.memory_statistics()
        self.assertEqual(after.held_physical_pages, before.held_physical_pages)
        self.assertEqual(after.backing_sections, before.backing_sections)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("dll_directory", type=Path)
    directory = parser.parse_args().dll_directory.resolve(strict=True)
    xmem.XMEM = c.WinDLL(str(directory / "xmem.dll"), use_last_error=True)
    unittest.main(argv=[__file__], verbosity=2)
