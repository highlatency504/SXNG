import argparse
from concurrent.futures import ThreadPoolExecutor
import ctypes
from ctypes import wintypes
from pathlib import Path
import struct
import unittest


XMEM = None
WIN32 = ctypes.WinDLL("kernel32", use_last_error=True)
WIN32.VirtualFree.argtypes = [ctypes.c_void_p, ctypes.c_size_t, wintypes.DWORD]
WIN32.VirtualFree.restype = wintypes.BOOL
WIN32.GetProcessHandleCount.argtypes = [wintypes.HANDLE, ctypes.POINTER(wintypes.DWORD)]
WIN32.GetProcessHandleCount.restype = wintypes.BOOL

NOT_SUPPORTED = 50
INVALID_ADDRESS = 487
INVALID_PARAMETER = 87
MEM_RESERVE_COMMIT = 0x3000
MEM_RELEASE = 0x8000
PAGE_READWRITE = 4
BATCH_PAGES = 8192
SIZE_T = ctypes.c_size_t
PAGE_POINTER = ctypes.POINTER(SIZE_T)


def bind(name, result, *arguments):
    function = getattr(XMEM, name)
    function.restype = result
    function.argtypes = arguments
    return function


def handle_count():
    count = wintypes.DWORD()
    if not WIN32.GetProcessHandleCount(ctypes.c_void_p(-1), ctypes.byref(count)):
        raise ctypes.WinError(ctypes.get_last_error())
    return count.value


class XmemCheck(unittest.TestCase):
    def test_guest_imports_are_exported(self):
        for name in (
            "XMemAlloc", "XMemAllocDefault", "XMemAllocatePhysicalPages", "XMemFree", "XMemFreeDefault",
            "XMemFreePhysicalPages", "XMemGetWorkingSetStatistics", "XMemIsToolsMemAvailable",
            "XMemMapPhysicalPages", "XMemMapPhysicalPagesScatter", "XMemTransferMemory", "XMemVirtualAlloc",
            "XMemVirtualQuery",
        ):
            with self.subTest(name=name):
                self.assertIsNotNone(getattr(XMEM, name))

    def test_aligned_allocations_and_owned_free(self):
        for alloc_name, free_name in (("XMemAllocDefault", "XMemFreeDefault"), ("XMemAlloc", "XMemFree")):
            with self.subTest(alloc=alloc_name):
                alloc = bind(alloc_name, ctypes.c_void_p, ctypes.c_size_t, ctypes.c_uint64)
                free = bind(free_name, None, ctypes.c_void_p, ctypes.c_uint64)
                attributes = 8 << 24
                address = alloc(317, attributes)
                self.assertTrue(address)
                try:
                    self.assertEqual(address % 256, 0)
                    ctypes.memmove(address + 310, b"sxng123", 7)
                    self.assertEqual(ctypes.string_at(address + 310, 7), b"sxng123")
                finally:
                    free(address, attributes)
                ctypes.set_last_error(0)
                free(address, attributes)
                self.assertEqual(ctypes.get_last_error(), INVALID_ADDRESS)

    def test_cpu_allocations_can_be_released_by_another_thread(self):
        allocate = bind("XMemAllocDefault", ctypes.c_void_p, ctypes.c_size_t, ctypes.c_uint64)
        free = bind("XMemFreeDefault", None, ctypes.c_void_p, ctypes.c_uint64)
        with ThreadPoolExecutor(max_workers=4) as workers:
            pointers = list(workers.map(lambda size: allocate(size, 0), range(32, 160)))
        live = set(pointers) - {None}
        try:
            self.assertEqual(len(live), len(pointers))
        finally:
            for pointer in live:
                ctypes.set_last_error(0)
                free(pointer, 0)
                self.assertEqual(ctypes.get_last_error(), 0)

    def test_unsupported_allocation_flags_and_invalid_size(self):
        alloc = bind("XMemAllocDefault", ctypes.c_void_p, ctypes.c_size_t, ctypes.c_uint64)
        for size, attrs, status in ((1, 1 << 33, NOT_SUPPORTED), (1, 17 << 24, NOT_SUPPORTED),
                                    (0, 0, INVALID_PARAMETER)):
            with self.subTest(size=size, attributes=attrs):
                self.assertIsNone(alloc(size, attrs))
                self.assertEqual(ctypes.get_last_error(), status)

    def test_virtual_pages_really_commit_and_decline_graphics_flags(self):
        allocate = bind("XMemVirtualAlloc", ctypes.c_void_p, ctypes.c_void_p, ctypes.c_size_t,
                        wintypes.DWORD, ctypes.c_uint64, wintypes.DWORD)
        address = allocate(None, 4097, MEM_RESERVE_COMMIT, 0, PAGE_READWRITE)
        self.assertTrue(address)
        try:
            self.assertEqual(ctypes.string_at(address + 4096, 1), b"\x00")
            ctypes.memmove(address + 4096, b"a", 1)
            self.assertEqual(ctypes.string_at(address + 4096, 1), b"a")
        finally:
            self.assertTrue(WIN32.VirtualFree(address, 0, MEM_RELEASE))
        self.assertIsNone(allocate(None, 4097, MEM_RESERVE_COMMIT, 8, PAGE_READWRITE))
        self.assertEqual(ctypes.get_last_error(), NOT_SUPPORTED)

    def test_physical_operations_preserve_outputs(self):
        allocate = bind("XMemAllocatePhysicalPages", wintypes.BOOL, ctypes.c_uint64, PAGE_POINTER, PAGE_POINTER)
        pages = (SIZE_T * 1)(42)
        count = SIZE_T(1)
        self.assertEqual(allocate(1 << 63, ctypes.byref(count), pages), 0)
        self.assertEqual(ctypes.get_last_error(), NOT_SUPPORTED)
        self.assertEqual((count.value, pages[0]), (1, 42))
        for requested in (0, (1 << 63) - 1):
            with self.subTest(requested=requested):
                count.value = requested
                self.assertEqual(allocate(0, ctypes.byref(count), pages), 0)
                self.assertEqual(ctypes.get_last_error(), INVALID_PARAMETER)
                self.assertEqual((count.value, pages[0]), (requested, 42))
        count.value = 1
        self.assertEqual(allocate(0, ctypes.byref(count), ctypes.byref(count)), 0)
        self.assertEqual(ctypes.get_last_error(), INVALID_PARAMETER)
        self.assertEqual(count.value, 1)
        statistics = bind("XMemGetWorkingSetStatistics", wintypes.BOOL, wintypes.DWORD, ctypes.c_void_p)
        buffer = ctypes.create_string_buffer(b"unchanged")
        self.assertEqual(statistics(0, buffer), 0)
        self.assertEqual(ctypes.get_last_error(), NOT_SUPPORTED)
        self.assertEqual(buffer.value, b"unchanged")

    def test_large_physical_batch_uses_one_section_and_releases_it(self):
        allocate = bind("XMemAllocatePhysicalPages", wintypes.BOOL, ctypes.c_uint64, PAGE_POINTER, PAGE_POINTER)
        free = bind("XMemFreePhysicalPages", wintypes.BOOL, SIZE_T, PAGE_POINTER)
        before = handle_count()
        pages = (SIZE_T * BATCH_PAGES)()
        count = SIZE_T(BATCH_PAGES)
        self.assertTrue(allocate(0x280, ctypes.byref(count), pages), ctypes.get_last_error())
        try:
            self.assertEqual(count.value, BATCH_PAGES)
            self.assertEqual(handle_count(), before + 1)
            self.assertEqual(pages[0] % 16, 0)
            self.assertGreater(pages[0], 0)
            self.assertLess(pages[-1] >> 4, 1 << 21)
            self.assertEqual(list(pages), list(range(pages[0], pages[0] + 16 * BATCH_PAGES, 16)))
            self.assertTrue(free(1, pages))
            self.assertTrue(free(1, pages))
            self.assertEqual(handle_count(), before + 1)
        finally:
            self.assertTrue(free(BATCH_PAGES, pages))
        self.assertEqual(handle_count(), before)

    def test_physical_batches_stay_live_when_a_retired_id_is_freed_again(self):
        allocate = bind("XMemAllocatePhysicalPages", wintypes.BOOL, ctypes.c_uint64, PAGE_POINTER, PAGE_POINTER)
        free = bind("XMemFreePhysicalPages", wintypes.BOOL, SIZE_T, PAGE_POINTER)
        before = handle_count()
        count = SIZE_T(1)
        first = (SIZE_T * 1)()
        second = (SIZE_T * 1)()
        self.assertTrue(allocate(0, ctypes.byref(count), first))
        try:
            self.assertTrue(allocate(0, ctypes.byref(count), second))
            try:
                self.assertGreater(second[0], first[0])
                self.assertEqual(handle_count(), before + 2)
            finally:
                self.assertTrue(free(1, second))
            self.assertTrue(free(1, second))
            self.assertEqual(handle_count(), before + 1)
        finally:
            self.assertTrue(free(1, first))
        self.assertEqual(handle_count(), before)

    def test_concurrent_physical_batches_have_disjoint_identifiers(self):
        allocate = bind("XMemAllocatePhysicalPages", wintypes.BOOL, ctypes.c_uint64, PAGE_POINTER, PAGE_POINTER)
        free = bind("XMemFreePhysicalPages", wintypes.BOOL, SIZE_T, PAGE_POINTER)

        def reserve(size):
            pages = (SIZE_T * size)()
            count = SIZE_T(size)
            self.assertTrue(allocate(0x280, ctypes.byref(count), pages))
            return pages

        before = handle_count()
        with ThreadPoolExecutor(max_workers=4) as workers:
            batches = list(workers.map(reserve, range(1, 21)))
        try:
            self.assertEqual(handle_count(), before + len(batches))
            self.assertEqual(len({page for pages in batches for page in pages}), sum(map(len, batches)))
        finally:
            for pages in reversed(batches):
                self.assertTrue(free(len(pages), pages))
        self.assertEqual(handle_count(), before)

    def test_virtual_query_reports_cpu_pages_from_current_process(self):
        allocate = bind("XMemVirtualAlloc", ctypes.c_void_p, ctypes.c_void_p, ctypes.c_size_t,
                        wintypes.DWORD, ctypes.c_uint64, wintypes.DWORD)
        query = bind("XMemVirtualQuery", wintypes.BOOL, ctypes.c_void_p, ctypes.c_void_p,
                     ctypes.c_void_p)
        address = allocate(None, 4097, MEM_RESERVE_COMMIT, 0, PAGE_READWRITE)
        self.assertTrue(address)
        try:
            result = ctypes.create_string_buffer(b"\xff" * 64, 64)
            self.assertEqual(query(None, address, result), 0)
            self.assertEqual(ctypes.get_last_error(), 6)
            self.assertEqual(result.raw, b"\xff" * 64)
            self.assertEqual(query(ctypes.c_void_p(-1), address + 4096, result), 1)
            base, allocation = struct.unpack_from("<QQ", result.raw)
            size, state, protection = struct.unpack_from("<QII", result.raw, 24)
            self.assertEqual((base, allocation), (address + 4096, address))
            self.assertGreaterEqual(size, 4096)
            self.assertEqual((state, protection), (0x1000, PAGE_READWRITE))
            self.assertEqual(result.raw[48:], bytes(16))
        finally:
            self.assertTrue(WIN32.VirtualFree(address, 0, MEM_RELEASE))


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("xmem", type=Path)
    selected = parser.parse_args()
    XMEM = ctypes.WinDLL(str(selected.xmem.resolve(strict=True)), use_last_error=True)
    unittest.main(argv=[__file__], verbosity=2)
