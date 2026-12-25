import argparse
from concurrent.futures import ThreadPoolExecutor
import ctypes
from ctypes import wintypes
from pathlib import Path
import struct
import subprocess
import sys
import unittest


XMEM = None
WIN32 = ctypes.WinDLL("kernel32", use_last_error=True)
WIN32.VirtualFree.argtypes = [ctypes.c_void_p, ctypes.c_size_t, wintypes.DWORD]
WIN32.VirtualFree.restype = wintypes.BOOL
WIN32.VirtualAlloc.argtypes = [ctypes.c_void_p, ctypes.c_size_t, wintypes.DWORD, wintypes.DWORD]
WIN32.VirtualAlloc.restype = ctypes.c_void_p
WIN32.VirtualProtect.argtypes = [ctypes.c_void_p, ctypes.c_size_t, wintypes.DWORD, ctypes.POINTER(wintypes.DWORD)]
WIN32.VirtualProtect.restype = wintypes.BOOL
WIN32.GetProcessHandleCount.argtypes = [wintypes.HANDLE, ctypes.POINTER(wintypes.DWORD)]
WIN32.GetProcessHandleCount.restype = wintypes.BOOL

NOT_SUPPORTED = 50
INVALID_ADDRESS = 487
INVALID_PARAMETER = 87
MEM_RESERVE_COMMIT = 0x3000
MEM_RELEASE = 0x8000
PAGE_READWRITE = 4
PAGE_NOACCESS = 1
PAGE_BYTES = 1 << 16
MEM_RESERVE = 0x2000
MEM_PRESERVE_PLACEHOLDER = 2
MEM_COALESCE_PLACEHOLDERS = 1
MEM_PLACEHOLDER = 0x42000
INVALID_ARGUMENT = ctypes.c_int32(0x80070057).value
FAIL = ctypes.c_int32(0x80004005).value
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


class Statistics(ctypes.Structure):
    _fields_ = [
        ("size", ctypes.c_uint32), ("version", ctypes.c_uint32),
        ("cpu_allocations", ctypes.c_uint64), ("cpu_bytes", ctypes.c_uint64),
        ("virtual_allocations", ctypes.c_uint64), ("virtual_reserved_bytes", ctypes.c_uint64),
        ("virtual_committed_bytes", ctypes.c_uint64),
        ("live_physical_pages", ctypes.c_uint64), ("held_physical_pages", ctypes.c_uint64),
        ("backing_sections", ctypes.c_uint64),
        ("backing_bytes", ctypes.c_uint64), ("reservations", ctypes.c_uint64),
        ("reserved_bytes", ctypes.c_uint64), ("mapped_views", ctypes.c_uint64),
        ("mapped_bytes", ctypes.c_uint64), ("ready_bytes", ctypes.c_uint64),
        ("host_total_physical_bytes", ctypes.c_uint64), ("host_available_physical_bytes", ctypes.c_uint64),
    ]


class MappedViewAddress(ctypes.Structure):
    _fields_ = [("value", ctypes.c_void_p)]

class GraphicsWriteSpan(ctypes.Structure):
    _fields_ = [("offset", SIZE_T), ("bytes", SIZE_T), ("data", ctypes.c_void_p)]


class AliasRange(ctypes.Structure):
    _fields_ = [("destination", SIZE_T), ("source", SIZE_T), ("pages", SIZE_T)]


HOST = ctypes.WinDLL("kernelbase", use_last_error=True)
HOST.UnmapViewOfFile2.argtypes = [ctypes.c_void_p, MappedViewAddress, wintypes.DWORD]
HOST.UnmapViewOfFile2.restype = wintypes.BOOL


def memory_statistics():
    query = bind("SxngQueryXMemStatistics", ctypes.c_int32, ctypes.c_void_p, SIZE_T)
    stats = Statistics()
    if query(ctypes.byref(stats), ctypes.sizeof(stats)) != 0:
        raise RuntimeError("memory statistics query failed")
    return stats


def reserve_graphics(count):
    configure = bind("SxngConfigureGraphicsAddressSpace", ctypes.c_int32,
                     ctypes.POINTER(ctypes.c_uint64), ctypes.POINTER(ctypes.c_uint64))
    low, high = ctypes.c_uint64(), ctypes.c_uint64()
    if configure(ctypes.byref(low), ctypes.byref(high)) != 0:
        raise RuntimeError("graphics address space configuration failed")
    reserve = bind("XMemVirtualAlloc", ctypes.c_void_p, ctypes.c_void_p, SIZE_T,
                   wintypes.DWORD, ctypes.c_uint64, wintypes.DWORD)
    address = reserve(None, count * PAGE_BYTES, MEM_PLACEHOLDER, 7, PAGE_NOACCESS)
    if not address:
        raise ctypes.WinError(ctypes.get_last_error())
    return address


def physical_frames(count):
    allocate = bind("XMemAllocatePhysicalPages", wintypes.BOOL, ctypes.c_uint64, PAGE_POINTER, PAGE_POINTER)
    requested, pages = SIZE_T(count), (SIZE_T * count)()
    if not allocate(0, ctypes.byref(requested), pages):
        raise ctypes.WinError(ctypes.get_last_error())
    return pages


def release_frames(pages):
    free = bind("XMemFreePhysicalPages", wintypes.BOOL, SIZE_T, PAGE_POINTER)
    return free(len(pages), pages)


def map_frames(address, count, pages=None):
    mapping = bind("XMemMapPhysicalPages", ctypes.c_void_p, ctypes.c_void_p, SIZE_T, PAGE_POINTER)
    return mapping(address, count, pages)


def validate_range(address, size, mapped=False):
    validate = bind("SxngValidateGraphicsRange", ctypes.c_int32, SIZE_T, SIZE_T, ctypes.c_int32)
    return validate(address, size, int(mapped))


def release_placeholder(address, count):
    if count > 1:
        WIN32.VirtualFree(address, count * PAGE_BYTES, MEM_RELEASE | MEM_COALESCE_PLACEHOLDERS)
    return WIN32.VirtualFree(address, 0, MEM_RELEASE)


def writeback_functions():
    capture = bind("SxngCaptureGraphicsWriteRange", ctypes.c_int32, SIZE_T, SIZE_T,
                   ctypes.POINTER(ctypes.c_uint64))
    publish = bind("SxngPublishGraphicsWriteRange", ctypes.c_int32, ctypes.c_uint64,
                   ctypes.POINTER(GraphicsWriteSpan), SIZE_T)
    cancel = bind("SxngCancelGraphicsWriteRange", ctypes.c_int32, ctypes.c_uint64)
    return capture, publish, cancel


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

    def test_dsp_work_memory_is_aligned_and_owned_by_the_cpu_allocator(self):
        allocate = bind("XMemAllocDefault", ctypes.c_void_p, ctypes.c_size_t, ctypes.c_uint64)
        free = bind("XMemFreeDefault", None, ctypes.c_void_p, ctypes.c_uint64)
        attributes = 0xf0814000
        size = 6 * PAGE_BYTES
        address = allocate(size, attributes)
        self.assertTrue(address)
        try:
            self.assertEqual(address % PAGE_BYTES, 0)
            self.assertNotEqual(validate_range(address, size), 0)
            ctypes.memmove(address + size - 4, b"work", 4)
            self.assertEqual(ctypes.string_at(address + size - 4, 4), b"work")
        finally:
            free(address, attributes)
        free(address, attributes)
        self.assertEqual(ctypes.get_last_error(), INVALID_ADDRESS)

    def test_graphics_alias_batch_shares_backing_and_validates_before_applying(self):
        alias = bind("SxngAliasGraphicsPages", ctypes.c_int32, ctypes.POINTER(AliasRange), SIZE_T)
        source = reserve_graphics(3)
        destination = reserve_graphics(3)
        frames = physical_frames(3)
        self.addCleanup(release_frames, frames)
        for base in (source, destination):
            self.addCleanup(release_placeholder, base, 3)
            self.addCleanup(map_frames, base, 3)
        self.assertEqual(map_frames(source, 2, (SIZE_T * 2)(*frames[:2])), source)
        ctypes.memmove(source, b"zero", 4)
        ctypes.memmove(source + PAGE_BYTES, b"page", 4)
        invalid = (AliasRange * 2)(AliasRange(destination, source, 1),
                                  AliasRange(destination + PAGE_BYTES, source + 2 * PAGE_BYTES, 1))
        self.assertEqual(alias(invalid, len(invalid)), INVALID_ARGUMENT)
        self.assertNotEqual(validate_range(destination, 2 * PAGE_BYTES, mapped=True), 0)
        request = AliasRange(destination + PAGE_BYTES, source, 2)
        self.assertEqual(alias(ctypes.byref(request), 1), 0)
        self.assertNotEqual(validate_range(destination, PAGE_BYTES, mapped=True), 0)
        self.assertEqual(ctypes.string_at(destination + PAGE_BYTES, 4), b"zero")
        self.assertEqual(ctypes.string_at(destination + 2 * PAGE_BYTES, 4), b"page")
        ctypes.memmove(destination + 2 * PAGE_BYTES + 18, b"alias", 5)
        self.assertEqual(ctypes.string_at(source + PAGE_BYTES + 18, 5), b"alias")
        self.assertEqual(map_frames(source, 2), source)
        self.assertEqual(ctypes.string_at(destination + 2 * PAGE_BYTES + 18, 5), b"alias")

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

    def test_graphics_pool_maps_the_final_page_above_four_gibibytes(self):
        allocate = bind("XMemAllocatePhysicalPages", wintypes.BOOL,
                        ctypes.c_uint64, PAGE_POINTER, PAGE_POINTER)
        previous = memory_statistics()
        capacity = 0x185C0
        count, pages = SIZE_T(capacity), (SIZE_T * capacity)()
        self.assertTrue(allocate(0x380, ctypes.byref(count), pages), ctypes.get_last_error())
        self.addCleanup(release_frames, pages)
        self.assertEqual(count.value, capacity)
        self.assertEqual(pages[-1] - pages[0], (capacity - 1) * 16)
        pending = memory_statistics()
        self.assertEqual(pending.backing_sections, previous.backing_sections + 1)
        self.assertEqual(pending.backing_bytes, previous.backing_bytes + capacity * PAGE_BYTES)
        self.assertEqual(pending.ready_bytes, previous.ready_bytes)

        address = reserve_graphics(1)
        self.addCleanup(release_placeholder, address, 1)
        final_page = (SIZE_T * 1)(pages[-1])
        self.assertEqual(map_frames(address, 1, final_page), address)
        self.addCleanup(map_frames, address, 1)
        self.assertEqual(ctypes.string_at(address, 1), b"\0")
        ctypes.memmove(address, b"g", 1)
        self.assertEqual(ctypes.string_at(address, 1), b"g")
        mapped = memory_statistics()
        self.assertEqual(mapped.ready_bytes, previous.ready_bytes + PAGE_BYTES)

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

        before = memory_statistics()
        with ThreadPoolExecutor(max_workers=4) as workers:
            batches = list(workers.map(reserve, range(1, 21)))
        try:
            allocated = memory_statistics()
            page_count = sum(map(len, batches))
            self.assertEqual(allocated.backing_sections, before.backing_sections + len(batches))
            self.assertEqual(allocated.live_physical_pages, before.live_physical_pages + page_count)
            self.assertEqual(allocated.held_physical_pages, before.held_physical_pages + page_count)
            self.assertEqual(len({page for pages in batches for page in pages}), page_count)
        finally:
            for pages in reversed(batches):
                self.assertTrue(free(len(pages), pages))
        released = memory_statistics()
        self.assertEqual(released.backing_sections, before.backing_sections)
        self.assertEqual(released.live_physical_pages, before.live_physical_pages)
        self.assertEqual(released.held_physical_pages, before.held_physical_pages)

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

    def test_graphics_released_addresses_and_ordinary_reservations_are_refused(self):
        pages = physical_frames(1)
        try:
            for replaced in (False, True):
                with self.subTest(ordinary_reservation=replaced):
                    base = reserve_graphics(1)
                    self.assertEqual(validate_range(base, PAGE_BYTES), 0)
                    self.assertTrue(release_placeholder(base, 1))
                    ordinary = WIN32.VirtualAlloc(base, PAGE_BYTES, MEM_RESERVE, PAGE_NOACCESS) if replaced else None
                    try:
                        if replaced:
                            self.assertEqual(ordinary, base)
                        self.assertEqual(validate_range(base, PAGE_BYTES), INVALID_ARGUMENT)
                        self.assertIsNone(map_frames(base, 1, pages))
                        self.assertEqual(ctypes.get_last_error(), INVALID_ADDRESS)
                    finally:
                        if ordinary:
                            self.assertTrue(WIN32.VirtualFree(ordinary, 0, MEM_RELEASE))
        finally:
            self.assertTrue(release_frames(pages))

    def test_graphics_alias_backing_reclaimed_after_external_unmaps(self):
        initial = memory_statistics()
        base = reserve_graphics(2)
        pages = physical_frames(1)
        try:
            before = handle_count()
            self.assertEqual(map_frames(base, 2, (SIZE_T * 2)(pages[0], pages[0])), base)
            ctypes.memset(base + 113, 91, 1)
            self.assertEqual(ctypes.string_at(base + PAGE_BYTES + 113, 1), b"\x5b")
            self.assertTrue(release_frames(pages))
            retained = memory_statistics()
            self.assertEqual(retained.live_physical_pages, initial.live_physical_pages)
            self.assertEqual(retained.held_physical_pages, initial.held_physical_pages + 1)
            self.assertEqual(retained.backing_sections, initial.backing_sections + 1)
            self.assertEqual(retained.backing_bytes, initial.backing_bytes + PAGE_BYTES)
            self.assertEqual(retained.mapped_bytes, initial.mapped_bytes + 2 * PAGE_BYTES)
            self.assertEqual(handle_count(), before)
            self.assertIsNone(map_frames(base, 2, (SIZE_T * 2)(pages[0], pages[0])))
            self.assertEqual(ctypes.get_last_error(), INVALID_PARAMETER)
            self.assertEqual(ctypes.string_at(base + 113, 1), b"\x5b")
            self.assertTrue(HOST.UnmapViewOfFile2(ctypes.c_void_p(-1), MappedViewAddress(base), MEM_PRESERVE_PLACEHOLDER))
            self.assertEqual(validate_range(base, PAGE_BYTES, True), INVALID_ARGUMENT)
            self.assertEqual(validate_range(base, PAGE_BYTES), 0)
            self.assertEqual(ctypes.string_at(base + PAGE_BYTES + 113, 1), b"\x5b")
            self.assertEqual(memory_statistics().backing_sections, retained.backing_sections)
            self.assertTrue(HOST.UnmapViewOfFile2(ctypes.c_void_p(-1), MappedViewAddress(base + PAGE_BYTES),
                                                 MEM_PRESERVE_PLACEHOLDER))
            released = memory_statistics()
            self.assertEqual(released.backing_sections, initial.backing_sections)
            self.assertEqual(released.mapped_bytes, initial.mapped_bytes)
            self.assertEqual(released.held_physical_pages, initial.held_physical_pages)
            self.assertEqual(handle_count(), before - 1)
            self.assertIsNone(map_frames(base, 1, pages))
        finally:
            map_frames(base, 2)
            release_frames(pages)
            self.assertTrue(release_placeholder(base, 2))

    def test_graphics_equivalent_map_revalidates_externally_unmapped_view(self):
        base = reserve_graphics(1)
        pages = physical_frames(1)
        try:
            self.assertEqual(map_frames(base, 1, pages), base)
            ctypes.memmove(base, b"saved", 5)
            self.assertTrue(HOST.UnmapViewOfFile2(ctypes.c_void_p(-1), MappedViewAddress(base),
                                                 MEM_PRESERVE_PLACEHOLDER))
            self.assertEqual(map_frames(base, 1, pages), base)
            self.assertEqual(ctypes.string_at(base, 5), b"saved")
            self.assertEqual(validate_range(base, PAGE_BYTES, True), 0)
        finally:
            map_frames(base, 1)
            release_frames(pages)
            self.assertTrue(release_placeholder(base, 1))

    def test_graphics_final_identifier_retirement_reclaims_already_unmapped_backing(self):
        base = reserve_graphics(1)
        before = handle_count()
        pages = physical_frames(1)
        try:
            self.assertEqual(map_frames(base, 1, pages), base)
            self.assertEqual(handle_count(), before + 1)
            self.assertTrue(HOST.UnmapViewOfFile2(ctypes.c_void_p(-1), MappedViewAddress(base),
                                                 MEM_PRESERVE_PLACEHOLDER))
            self.assertTrue(release_frames(pages))
            self.assertEqual(handle_count(), before)
        finally:
            map_frames(base, 1)
            release_frames(pages)
            self.assertTrue(release_placeholder(base, 1))

    def test_graphics_protection_change_refuses_reads_and_equivalent_remap_recovers(self):
        initial = memory_statistics()
        base = reserve_graphics(1)
        pages = physical_frames(1)
        read = bind("SxngReadGraphicsRange", ctypes.c_int32, SIZE_T, SIZE_T, ctypes.c_void_p)
        old = wintypes.DWORD()
        try:
            self.assertEqual(map_frames(base, 1, pages), base)
            ctypes.memmove(base, b"known", 5)
            self.assertTrue(WIN32.VirtualProtect(base, PAGE_BYTES, PAGE_NOACCESS, ctypes.byref(old)))
            self.assertEqual(validate_range(base, PAGE_BYTES), 0)
            self.assertEqual(validate_range(base, PAGE_BYTES, True), INVALID_ARGUMENT)
            protected = memory_statistics()
            self.assertEqual(protected.mapped_bytes, initial.mapped_bytes + PAGE_BYTES)
            self.assertEqual(protected.ready_bytes, initial.ready_bytes)
            output = ctypes.create_string_buffer(b"kept!", 5)
            self.assertEqual(read(base, 5, output), INVALID_ARGUMENT)
            self.assertEqual(output.raw, b"kept!")
            self.assertEqual(map_frames(base, 1, pages), base)
            self.assertEqual(validate_range(base, PAGE_BYTES, True), 0)
            self.assertEqual(read(base, 5, output), 0)
            self.assertEqual(output.raw, b"known")
        finally:
            WIN32.VirtualProtect(base, PAGE_BYTES, PAGE_READWRITE, ctypes.byref(old))
            map_frames(base, 1)
            release_frames(pages)
            self.assertTrue(release_placeholder(base, 1))

    def test_graphics_partial_release_preserves_owned_neighbors_and_rejects_mixed_remap(self):
        base = reserve_graphics(3)
        pages = physical_frames(3)
        middle, last = base + PAGE_BYTES, base + 2 * PAGE_BYTES
        scatter = bind("XMemMapPhysicalPagesScatter", wintypes.BOOL, ctypes.c_void_p, SIZE_T, PAGE_POINTER)
        try:
            self.assertTrue(WIN32.VirtualFree(middle, PAGE_BYTES, MEM_RELEASE | MEM_PRESERVE_PLACEHOLDER))
            self.assertTrue(WIN32.VirtualFree(middle, 0, MEM_RELEASE))
            self.assertEqual(validate_range(middle, PAGE_BYTES), INVALID_ARGUMENT)
            self.assertEqual(validate_range(base, PAGE_BYTES), 0)
            self.assertEqual(validate_range(last, PAGE_BYTES), 0)
            self.assertTrue(scatter((SIZE_T * 2)(base, last), 2, (SIZE_T * 2)(pages[0], pages[2])))
            ctypes.memset(base, 27, 1)
            ctypes.memset(last, 64, 1)
            self.assertIsNone(map_frames(base, 3, pages))
            self.assertEqual(ctypes.string_at(base, 1), b"\x1b")
            self.assertEqual(ctypes.string_at(last, 1), b"@")
        finally:
            for address in (base, last):
                map_frames(address, 1)
                self.assertTrue(release_placeholder(address, 1))
            release_frames(pages)

    def test_internal_memory_statistics_preserve_output_and_count_cpu_allocations(self):
        query = bind("SxngQueryXMemStatistics", ctypes.c_int32, ctypes.c_void_p, SIZE_T)
        output = ctypes.create_string_buffer(b"\xff" * ctypes.sizeof(Statistics), ctypes.sizeof(Statistics))
        self.assertEqual(query(output, ctypes.sizeof(Statistics) - 1), INVALID_ARGUMENT)
        self.assertEqual(output.raw, b"\xff" * ctypes.sizeof(Statistics))
        initial = memory_statistics()
        self.assertEqual((initial.size, initial.version), (ctypes.sizeof(Statistics), 1))
        self.assertGreater(initial.host_total_physical_bytes, 0)
        self.assertLessEqual(initial.host_available_physical_bytes, initial.host_total_physical_bytes)
        allocate = bind("XMemAllocDefault", ctypes.c_void_p, SIZE_T, ctypes.c_uint64)
        free = bind("XMemFreeDefault", None, ctypes.c_void_p, ctypes.c_uint64)
        address = allocate(317, 0)
        self.assertTrue(address)
        try:
            current = memory_statistics()
            self.assertEqual(current.cpu_allocations, initial.cpu_allocations + 1)
            self.assertEqual(current.cpu_bytes, initial.cpu_bytes + 317)
        finally:
            free(address, 0)
        self.assertEqual(memory_statistics().cpu_allocations, initial.cpu_allocations)

    def test_configured_budget_in_separate_process(self):
        test = Path(__file__).resolve().parents[1] / "xmem-residency" / "check_budget.py"
        result = subprocess.run([sys.executable, "-B", str(test), XMEM._name],
                                capture_output=True, text=True, timeout=30)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)

    def test_private_value_capture_rejects_a_released_allocation(self):
        allocate = bind("XMemVirtualAlloc", ctypes.c_void_p, ctypes.c_void_p, SIZE_T,
                        wintypes.DWORD, ctypes.c_uint64, wintypes.DWORD)
        capture = bind("SxngCaptureGraphicsValue", ctypes.c_int32, SIZE_T, SIZE_T,
                       ctypes.POINTER(ctypes.c_uint64))
        publish = bind("SxngPublishGraphicsValue", ctypes.c_int32, ctypes.c_uint64,
                       ctypes.c_uint64)
        address = allocate(None, PAGE_BYTES, MEM_RESERVE_COMMIT, 3, PAGE_READWRITE)
        self.assertTrue(address)
        token = ctypes.c_uint64()
        try:
            self.assertEqual(capture(address + 4, 4, ctypes.byref(token)), 0)
            self.assertEqual(publish(token, 0x11223344), 0)
            self.assertEqual(ctypes.string_at(address, 12), b"\0\0\0\0\x44\x33\x22\x11\0\0\0\0")
            self.assertEqual(capture(address + 4, 4, ctypes.byref(token)), 0)
        finally:
            self.assertTrue(WIN32.VirtualFree(address, 0, MEM_RELEASE))
        self.assertEqual(publish(token, 0), INVALID_ARGUMENT)

    def test_private_writeback_token_rejects_a_released_graphics_allocation(self):
        allocate = bind("XMemVirtualAlloc", ctypes.c_void_p, ctypes.c_void_p, SIZE_T,
                        wintypes.DWORD, ctypes.c_uint64, wintypes.DWORD)
        capture, publish, cancel = writeback_functions()
        original = allocate(None, PAGE_BYTES, MEM_RESERVE_COMMIT, 3, PAGE_READWRITE)
        self.assertTrue(original)
        token = ctypes.c_uint64()
        try:
            self.assertEqual(capture(original, 32, ctypes.byref(token)), 0)
        finally:
            self.assertTrue(WIN32.VirtualFree(original, 0, MEM_RELEASE))

        replacement = allocate(None, PAGE_BYTES, MEM_RESERVE_COMMIT, 3, PAGE_READWRITE)
        self.assertTrue(replacement)
        payload = ctypes.create_string_buffer(b"replay")
        spans = (GraphicsWriteSpan * 1)((4, 6, ctypes.addressof(payload)))
        try:
            self.assertEqual(publish(token, spans, 1), INVALID_ARGUMENT)
            self.assertEqual(ctypes.string_at(replacement, 32), bytes(32))
        finally:
            cancel(token)
            self.assertTrue(WIN32.VirtualFree(replacement, 0, MEM_RELEASE))

    def test_graphics_value_reads_follow_the_original_mapped_backing(self):
        capture = bind("SxngCaptureGraphicsValue", ctypes.c_int32, SIZE_T, SIZE_T,
                       ctypes.POINTER(ctypes.c_uint64))
        read = bind("SxngReadCapturedGraphicsValue", ctypes.c_int32, ctypes.c_uint64,
                    ctypes.POINTER(ctypes.c_uint64))
        cancel = bind("SxngCancelGraphicsWriteRange", ctypes.c_int32, ctypes.c_uint64)
        base = reserve_graphics(1)
        pages = physical_frames(2)
        token, value = ctypes.c_uint64(), ctypes.c_uint64()
        try:
            self.assertEqual(map_frames(base, 1, (SIZE_T * 1)(pages[0])), base)
            self.assertEqual(capture(base, 8, ctypes.byref(token)), 0)
            for expected in (0x1234, 0xFEDCBA9876543210):
                ctypes.c_uint64.from_address(base).value = expected
                self.assertEqual(read(token, ctypes.byref(value)), 0)
                self.assertEqual(value.value, expected)
            self.assertEqual(read(token, None), INVALID_ARGUMENT)
            self.assertEqual(map_frames(base, 1, (SIZE_T * 1)(pages[1])), base)
            ctypes.c_uint64.from_address(base).value = 0x4321
            self.assertEqual(read(token, ctypes.byref(value)), INVALID_ARGUMENT)
            self.assertEqual(value.value, 0xFEDCBA9876543210)
            self.assertEqual(cancel(token), 0)
            self.assertEqual(read(token, ctypes.byref(value)), INVALID_ARGUMENT)
            self.assertEqual(value.value, 0xFEDCBA9876543210)
        finally:
            if token.value:
                cancel(token)
            map_frames(base, 1)
            release_frames(pages)
            self.assertTrue(release_placeholder(base, 1))

    def test_graphics_value_reads_zero_extend_and_preserve_private_output_on_failure(self):
        allocate = bind("XMemVirtualAlloc", ctypes.c_void_p, ctypes.c_void_p, SIZE_T,
                        wintypes.DWORD, ctypes.c_uint64, wintypes.DWORD)
        capture = bind("SxngCaptureGraphicsValue", ctypes.c_int32, SIZE_T, SIZE_T,
                       ctypes.POINTER(ctypes.c_uint64))
        read = bind("SxngReadCapturedGraphicsValue", ctypes.c_int32, ctypes.c_uint64,
                    ctypes.POINTER(ctypes.c_uint64))
        cancel = bind("SxngCancelGraphicsWriteRange", ctypes.c_int32, ctypes.c_uint64)
        address = allocate(None, PAGE_BYTES, MEM_RESERVE_COMMIT, 3, PAGE_READWRITE)
        self.assertTrue(address)
        token, value = ctypes.c_uint64(), ctypes.c_uint64(0xFFFFFFFFFFFFFFFF)
        old = wintypes.DWORD()
        try:
            try:
                ctypes.c_uint32.from_address(address + 4).value = 0xFEDCBA98
                self.assertEqual(capture(address + 4, 4, ctypes.byref(token)), 0)
                self.assertEqual(read(token, ctypes.byref(value)), 0)
                self.assertEqual(value.value, 0xFEDCBA98)
                self.assertTrue(WIN32.VirtualProtect(address, PAGE_BYTES, PAGE_NOACCESS, ctypes.byref(old)))
                self.assertNotEqual(read(token, ctypes.byref(value)), 0)
                self.assertEqual(value.value, 0xFEDCBA98)
            finally:
                self.assertTrue(WIN32.VirtualFree(address, 0, MEM_RELEASE))
            self.assertEqual(read(token, ctypes.byref(value)), INVALID_ARGUMENT)
            self.assertEqual(value.value, 0xFEDCBA98)
        finally:
            if token.value:
                cancel(token)

    def test_graphics_writeback_preserves_disjoint_bytes(self):
        capture, publish, cancel = writeback_functions()
        base = reserve_graphics(3)
        pages = physical_frames(5)
        mapped = (SIZE_T * 3)(pages[0], pages[2], pages[4])
        token = ctypes.c_uint64(42)
        address = base + PAGE_BYTES - 8
        payload = ctypes.create_string_buffer(b"abcdefghij")
        pointer = ctypes.addressof(payload)
        writes = (GraphicsWriteSpan * 2)(
            (2, 4, pointer), (12, 6, pointer + 4))
        try:
            self.assertEqual(capture(address, 32, ctypes.byref(token)), INVALID_ARGUMENT)
            self.assertEqual(token.value, 42)
            self.assertEqual(map_frames(base, 3, mapped), base)
            ctypes.memset(address - 4, 0x33, 40)
            self.assertEqual(capture(address, 32, ctypes.byref(token)), 0)
            self.assertEqual(map_frames(base, 3, mapped), base)
            self.assertTrue(release_frames((SIZE_T * 1)(pages[1])))
            self.assertEqual(map_frames(base + 2 * PAGE_BYTES, 1, (SIZE_T * 1)(pages[3])),
                             base + 2 * PAGE_BYTES)
            ctypes.memset(address + 8, 0x44, 1)
            before = bytearray(ctypes.string_at(address - 4, 40))
            before[6:10] = b"abcd"
            before[16:22] = b"efghij"
            self.assertEqual(publish(token.value, writes, 2), 0)
            self.assertEqual(ctypes.string_at(address - 4, 40), before)
            self.assertEqual(publish(token.value, writes, 2), INVALID_ARGUMENT)
            self.assertEqual(cancel(token.value), INVALID_ARGUMENT)
        finally:
            cancel(token.value)
            map_frames(base, 3)
            release_frames(pages)
            self.assertTrue(release_placeholder(base, 3))

    def test_graphics_writeback_rejects_replaced_or_retired_pages(self):
        capture, publish, cancel = writeback_functions()
        validate_capture = bind("SxngValidateGraphicsWriteCapture", ctypes.c_int32, ctypes.c_uint64)
        base = reserve_graphics(2)
        pages = physical_frames(3)
        original = (SIZE_T * 2)(pages[0], pages[1])
        changed = (SIZE_T * 2)(pages[0], pages[2])
        token = ctypes.c_uint64()
        data = ctypes.create_string_buffer(b"overwrite")
        writes = (GraphicsWriteSpan * 2)(
            (0, 9, ctypes.addressof(data)), (PAGE_BYTES, 9, ctypes.addressof(data)))
        try:
            self.assertEqual(map_frames(base, 2, original), base)
            ctypes.memset(base, 0x21, 2 * PAGE_BYTES)
            self.assertEqual(capture(base, 2 * PAGE_BYTES, ctypes.byref(token)), 0)
            self.assertEqual(validate_capture(token.value), 0)
            self.assertEqual(map_frames(base, 2, changed), base)
            self.assertEqual(map_frames(base, 2, original), base)
            self.assertEqual(validate_capture(token.value), INVALID_ARGUMENT)
            self.assertEqual(publish(token.value, writes, 2), INVALID_ARGUMENT)
            self.assertEqual(ctypes.string_at(base, 2 * PAGE_BYTES), b"!" * (2 * PAGE_BYTES))

            self.assertEqual(capture(base, 2 * PAGE_BYTES, ctypes.byref(token)), 0)
            self.assertEqual(map_frames(base, 2), base)
            self.assertEqual(map_frames(base, 2, original), base)
            self.assertEqual(publish(token.value, writes, 2), INVALID_ARGUMENT)
            self.assertEqual(ctypes.string_at(base, 2 * PAGE_BYTES), b"!" * (2 * PAGE_BYTES))

            self.assertEqual(capture(base, 2 * PAGE_BYTES, ctypes.byref(token)), 0)
            self.assertTrue(HOST.UnmapViewOfFile2(ctypes.c_void_p(-1), MappedViewAddress(base),
                                                 MEM_PRESERVE_PLACEHOLDER))
            self.assertEqual(map_frames(base, 2, original), base)
            self.assertEqual(publish(token.value, writes, 2), INVALID_ARGUMENT)
            self.assertEqual(ctypes.string_at(base, 2 * PAGE_BYTES), b"!" * (2 * PAGE_BYTES))

            self.assertEqual(capture(base, 2 * PAGE_BYTES, ctypes.byref(token)), 0)
            self.assertEqual(validate_capture(token.value), 0)
            self.assertTrue(release_frames((SIZE_T * 1)(pages[1])))
            self.assertEqual(validate_capture(token.value), INVALID_ARGUMENT)
            self.assertEqual(publish(token.value, writes, 2), INVALID_ARGUMENT)
            self.assertEqual(ctypes.string_at(base, 2 * PAGE_BYTES), b"!" * (2 * PAGE_BYTES))
            self.assertEqual(capture(base, 2 * PAGE_BYTES, ctypes.byref(token)), INVALID_ARGUMENT)
        finally:
            cancel(token.value)
            map_frames(base, 2)
            release_frames(pages)
            self.assertTrue(release_placeholder(base, 2))

    def test_graphics_writeback_rejects_invalid_spans_and_inaccessible_destinations(self):
        capture, publish, cancel = writeback_functions()
        base = reserve_graphics(2)
        pages = physical_frames(2)
        token = ctypes.c_uint64()
        old = wintypes.DWORD()
        data = ctypes.create_string_buffer(b"updated")
        pointer = ctypes.addressof(data)
        valid = (GraphicsWriteSpan * 2)((0, 7, pointer), (PAGE_BYTES, 7, pointer))
        invalid = (
            ((0, 7, pointer), (3, 5, pointer)),
            ((0, 7, pointer), (2 * PAGE_BYTES - 2, 7, pointer)),
            ((0, 7, pointer), (PAGE_BYTES, 0, pointer)),
            ((0, 7, pointer), (PAGE_BYTES, 7, None)),
            ((0, 7, pointer), (PAGE_BYTES, 7, 1)),
        )
        try:
            self.assertEqual(map_frames(base, 2, pages), base)
            ctypes.memset(base, 0x55, 2 * PAGE_BYTES)
            for index, spans in enumerate(invalid):
                with self.subTest(case=index):
                    self.assertEqual(capture(base, 2 * PAGE_BYTES, ctypes.byref(token)), 0)
                    self.assertEqual(publish(token.value, (GraphicsWriteSpan * 2)(*spans), 2),
                                     FAIL if index == len(invalid) - 1 else INVALID_ARGUMENT)
                    self.assertEqual(ctypes.string_at(base, 2 * PAGE_BYTES), b"U" * (2 * PAGE_BYTES))
                    self.assertEqual(publish(token.value, valid, 2), INVALID_ARGUMENT)

            self.assertEqual(capture(base, 2 * PAGE_BYTES, ctypes.byref(token)), 0)
            descriptor = ctypes.cast(8, ctypes.POINTER(GraphicsWriteSpan))
            self.assertEqual(publish(token.value, descriptor, 1), FAIL)
            self.assertEqual(ctypes.string_at(base, 2 * PAGE_BYTES), b"U" * (2 * PAGE_BYTES))
            self.assertEqual(capture(base, 2 * PAGE_BYTES, ctypes.byref(token)), 0)
            self.assertTrue(WIN32.VirtualProtect(base + PAGE_BYTES, PAGE_BYTES, PAGE_NOACCESS,
                                                 ctypes.byref(old)))
            self.assertEqual(publish(token.value, valid, 2), INVALID_ARGUMENT)
            self.assertEqual(ctypes.string_at(base, PAGE_BYTES), b"U" * PAGE_BYTES)
            self.assertTrue(WIN32.VirtualProtect(base + PAGE_BYTES, PAGE_BYTES, PAGE_READWRITE,
                                                 ctypes.byref(old)))
            self.assertEqual(ctypes.string_at(base, 2 * PAGE_BYTES), b"U" * (2 * PAGE_BYTES))
            self.assertEqual(capture(base, 2 * PAGE_BYTES, ctypes.byref(token)), 0)
            self.assertEqual(cancel(token.value), 0)
            self.assertEqual(publish(token.value, valid, 2), INVALID_ARGUMENT)
            self.assertEqual(ctypes.string_at(base, 2 * PAGE_BYTES), b"U" * (2 * PAGE_BYTES))
        finally:
            cancel(token.value)
            WIN32.VirtualProtect(base + PAGE_BYTES, PAGE_BYTES, PAGE_READWRITE, ctypes.byref(old))
            map_frames(base, 2)
            release_frames(pages)
            self.assertTrue(release_placeholder(base, 2))

    def test_graphics_writeback_token_is_single_use_across_threads(self):
        capture, publish, cancel = writeback_functions()
        base = reserve_graphics(1)
        pages = physical_frames(1)
        token = ctypes.c_uint64()
        data = ctypes.create_string_buffer(b"complete")
        spans = (GraphicsWriteSpan * 1)((4, 8, ctypes.addressof(data)))
        try:
            self.assertEqual(map_frames(base, 1, pages), base)
            self.assertEqual(capture(base, 32, ctypes.byref(token)), 0)
            with ThreadPoolExecutor(max_workers=8) as workers:
                results = list(workers.map(lambda _: publish(token.value, spans, 1), range(32)))
            self.assertEqual(results.count(0), 1)
            self.assertEqual(results.count(INVALID_ARGUMENT), 31)
            self.assertEqual(ctypes.string_at(base + 4, 8), b"complete")
        finally:
            cancel(token.value)
            map_frames(base, 1)
            release_frames(pages)
            self.assertTrue(release_placeholder(base, 1))


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("xmem", type=Path)
    selected = parser.parse_args()
    XMEM = ctypes.WinDLL(str(selected.xmem.resolve(strict=True)), use_last_error=True)
    unittest.main(argv=[__file__], verbosity=2)
