import argparse
import ctypes as c
from ctypes import wintypes
from pathlib import Path
import sys
import threading
import unittest
import zlib

ROOT = Path(__file__).resolve().parents[1]
sys.path[:0] = [str(ROOT / "storage"), str(ROOT / "compat-abi")]

import abi
import check as storage
import check_xmem as xmem

PAGE = xmem.PAGE_BYTES
OK = abi.OK
PHYSICAL_TARGET, PHYSICAL_SOURCE = 1 << 21, 1 << 23


class Span:
    def __init__(self, address, size):
        self.address, self.size = address, size

    def data(self):
        return c.string_at(self.address, self.size)

    def fill(self, value):
        c.memset(self.address, value, self.size)


class StorageMemoryCheck(storage.StorageCase):
    def frames(self, count):
        pages = xmem.physical_frames(count)
        self.addCleanup(xmem.release_frames, pages)
        return pages

    def reservation(self, count):
        address = xmem.reserve_graphics(count)
        self.addCleanup(xmem.release_placeholder, address, count)
        return address

    def mapping(self, pages):
        address = self.reservation(len(pages))
        self.map(address, pages)
        self.addCleanup(xmem.map_frames, address, len(pages))
        return address

    def map(self, address, pages):
        self.assertTrue(xmem.map_frames(address, len(pages), pages))

    def scattered(self, count):
        batches = [self.frames(count), self.frames(count)]
        order = [batches[index % 2][count - 1 - index] for index in range(count)]
        return (c.c_size_t * count)(*order)

    def assert_same_backing(self, before):
        after = xmem.memory_statistics()
        for field in ("held_physical_pages", "backing_sections", "reservations", "mapped_views"):
            self.assertEqual(getattr(after, field), getattr(before, field), field)

    def test_reads_fill_cpu_allocations(self):
        plain = storage.text(3 * PAGE + 17)
        packed = zlib.compress(plain)
        file, queue = self.file(plain + bytes(-len(plain) % 16) + packed), self.queue()
        offset = len(plain) + -len(plain) % 16
        allocate = xmem.bind("XMemAllocDefault", c.c_void_p, c.c_size_t, c.c_uint64)
        free = xmem.bind("XMemFreeDefault", None, c.c_void_p, c.c_uint64)
        reserve = xmem.bind("XMemVirtualAlloc", c.c_void_p, c.c_void_p, c.c_size_t, wintypes.DWORD, c.c_uint64,
                            wintypes.DWORD)
        heap = allocate(len(plain), 0)
        self.addCleanup(free, heap, 0)
        committed = reserve(None, len(plain), xmem.MEM_RESERVE_COMMIT, 0, xmem.PAGE_READWRITE)
        self.addCleanup(xmem.WIN32.VirtualFree, committed, 0, xmem.MEM_RELEASE)
        for address in (heap, committed):
            for start, size, options in ((0, len(plain), 0), (offset, len(packed), abi.ZLIB)):
                target = Span(address, len(plain))
                target.fill(0)
                queue.enqueue(storage.read(file, start, size, target, options))
                self.assertEqual((self.finish(queue), target.data()), (OK, plain))

    def test_reads_cross_scattered_physical_views(self):
        pages = self.scattered(12)
        first, alias = self.mapping(pages), self.mapping(pages)
        plain = storage.noise(10 * PAGE + 333)
        packed = zlib.compress(plain, 1)
        file, queue = self.file(plain + bytes(-len(plain) % 16) + packed), self.queue()
        offset = len(plain) + -len(plain) % 16
        for start, size, options in ((0, len(plain), 0), (offset, len(packed), abi.ZLIB)):
            with self.subTest(options=options):
                whole = Span(first, 12 * PAGE)
                whole.fill(0x5A)
                queue.enqueue(storage.read(file, start, size, Span(first + 4001, len(plain)), options))
                self.assertEqual(self.finish(queue), OK)
                expected = b"\x5a" * 4001 + plain
                expected += b"\x5a" * (whole.size - len(expected))
                self.assertEqual(Span(alias, whole.size).data(), expected)

    def test_memory_sources_move_between_physical_mappings(self):
        plain = storage.text(5 * PAGE + 9)
        packed = zlib.compress(plain)
        source, target = self.mapping(self.scattered(6)), Span(self.mapping(self.scattered(6)), len(plain))
        queue = self.memory_queue()
        for content, options in ((plain, 0), (packed, abi.ZLIB)):
            c.memmove(source, content, len(content))
            target.fill(0)
            queue.enqueue(abi.Request(options=options | abi.MEMORY, destination=target.address,
                                      destination_size=target.size, source=source, source_size=len(content)))
            self.assertEqual((self.finish(queue), target.data()), (OK, plain))

    def test_reads_into_unmapped_pages_fail_without_stopping_the_queue(self):
        pages = self.frames(1)
        address = self.reservation(2)
        self.map(address, pages)
        self.addCleanup(xmem.map_frames, address, 1)
        file, queue = self.file(storage.noise(2 * PAGE)), self.queue()
        packed = zlib.compress(storage.text(2 * PAGE))
        compressed = self.file(packed)
        for request in (storage.read(file, 0, 2 * PAGE, Span(address, 2 * PAGE)),
                        storage.read(compressed, 0, len(packed), Span(address, 2 * PAGE), abi.ZLIB)):
            queue.enqueue(request)
            self.assertEqual(self.finish(queue), abi.NO_ACCESS)
        queue.enqueue(storage.read(file, 0, PAGE, Span(address, PAGE)))
        self.assertEqual((self.finish(queue), Span(address, PAGE).data()), (OK, storage.noise(2 * PAGE)[:PAGE]))

    def test_cancelled_reads_leave_reused_pages_untouched(self):
        pages = self.frames(4)
        address = self.mapping(pages)
        file, queue, statuses = self.file(storage.noise(4 * PAGE)), self.queue(), self.statuses()
        release = self.lock(file)
        retries = storage.FACTORY.stats().storage_retries
        queue.enqueue(storage.read(file, 0, 4 * PAGE, Span(address, 4 * PAGE), tag=1))
        queue.enqueue(storage.read(file, 16, 2 * PAGE, Span(address, 2 * PAGE), tag=1))
        queue.status(statuses, 0)
        queue.submit()
        storage.until(lambda: storage.FACTORY.stats().storage_retries > retries)
        queue.cancel(1, 1)
        storage.until(lambda: statuses.complete(0))
        release()
        self.assertEqual(statuses.result(0), OK)
        self.assertTrue(xmem.map_frames(address, len(pages)))
        self.map(address, (c.c_size_t * 4)(*reversed(pages)))
        whole = Span(address, 4 * PAGE)
        whole.fill(0x3C)
        queue.enqueue(storage.read(file, 0, 64, Span(address, 64)))
        self.assertEqual(self.finish(queue), OK)
        self.assertEqual(whole.data(), storage.noise(4 * PAGE)[:64] + b"\x3c" * (4 * PAGE - 64))

    def test_closing_releases_pages_for_independent_queues(self):
        plain = storage.text(2 * PAGE)
        packed = zlib.compress(plain)
        file, before, problems = self.file(packed), xmem.memory_statistics(), []

        def session():
            for _ in range(12):
                pages = xmem.physical_frames(3)
                address = xmem.reserve_graphics(3)
                mapped = xmem.map_frames(address, 3, pages)
                queue = abi.Queue(storage.FACTORY.create_queue1()[1])
                for start in (0, 64, PAGE):
                    queue.enqueue(storage.read(file, 0, len(packed), Span(address + start, len(plain)), abi.ZLIB))
                    queue.close() if start == PAGE else queue.submit()
                    if start != PAGE:
                        self.finish(queue)
                if not mapped or Span(address + PAGE, len(plain)).data() != plain or queue.error().count:
                    problems.append(address)
                queue.release()
                xmem.map_frames(address, 3)
                xmem.release_placeholder(address, 3)
                xmem.release_frames(pages)

        sessions = [threading.Thread(target=session) for _ in range(4)]
        for item in sessions:
            item.start()
        for item in sessions:
            item.join()
        self.assertEqual(problems, [])
        self.assert_same_backing(before)

    def physical_read(self, file, offset, size, pages, start, length, options=0, tag=0):
        request = storage.read(file, offset, size, Span(c.addressof(pages), length), options | PHYSICAL_TARGET, tag)
        request.page_offset, request.keep = start, pages
        return request

    def test_physical_destinations_receive_files_in_list_order(self):
        pages = self.scattered(12)
        whole = Span(self.mapping(pages), 12 * PAGE)
        plain = storage.noise(10 * PAGE + 333)
        packed = zlib.compress(plain, 1)
        padding = bytes(-len(plain) % 16)
        file, queue = self.file(plain + padding + packed), self.queue()
        offset = len(plain) + len(padding)
        for start, size, options in ((0, len(plain), 0), (offset, len(packed), abi.ZLIB)):
            with self.subTest(options=options):
                whole.fill(0x5A)
                queue.enqueue(self.physical_read(file, start, size, pages, 4001, len(plain), options))
                self.assertEqual(self.finish(queue), OK)
                expected = b"\x5a" * 4001 + plain
                self.assertEqual(whole.data(), expected + b"\x5a" * (whole.size - len(expected)))

    def test_physical_offsets_reach_both_page_edges(self):
        pages = self.scattered(3)
        whole, plain = Span(self.mapping(pages), 3 * PAGE), storage.noise(2 * PAGE)
        file, queue = self.file(plain), self.queue()
        for start, length in ((0, 1), (0, PAGE), (PAGE - 1, 1), (PAGE - 1, 2), (1, 2 * PAGE - 1), (PAGE - 1, PAGE + 1)):
            with self.subTest(start=start, length=length):
                whole.fill(0x11)
                used = (start + length + PAGE - 1) // PAGE
                listed = (c.c_size_t * used)(*pages[:used])
                queue.enqueue(self.physical_read(file, 0, length, listed, start, length))
                self.assertEqual(self.finish(queue), OK)
                expected = b"\x11" * start + plain[:length]
                self.assertEqual(whole.data(), expected + b"\x11" * (whole.size - len(expected)))

    def test_memory_requests_combine_physical_and_virtual_ranges(self):
        plain = storage.text(3 * PAGE + 9)
        packed = zlib.compress(plain)
        first, second = self.scattered(4), self.scattered(4)
        source, target = self.mapping(first), self.mapping(second)
        queue = self.memory_queue()
        for content, options in ((plain, 0), (packed, abi.ZLIB)):
            for physical_source, physical_target in ((True, True), (True, False), (False, True)):
                with self.subTest(options=options, source=physical_source, target=physical_target):
                    c.memmove(source + 77, content, len(content))
                    Span(target, 4 * PAGE).fill(0)
                    request = abi.Request(options=options | abi.MEMORY, destination=target + 5,
                                          destination_size=len(plain), source=source + 77, source_size=len(content))
                    if physical_source:
                        request.options |= PHYSICAL_SOURCE
                        request.source, request.file_offset = c.addressof(first), 0xABCD0000 | 77
                    if physical_target:
                        request.options |= PHYSICAL_TARGET
                        request.destination, request.page_offset = c.addressof(second), 0xABCD0000 | 5
                    queue.enqueue(request)
                    self.assertEqual((self.finish(queue), Span(target + 5, len(plain)).data()), (OK, plain))

    def test_enqueued_lists_can_be_reused_and_their_pages_retired(self):
        before = xmem.memory_statistics()
        pages = xmem.physical_frames(4)
        address = xmem.reserve_graphics(4)
        self.assertTrue(xmem.map_frames(address, 2, pages))
        plain = storage.noise(4 * PAGE)
        file, queue, statuses = self.file(plain), self.queue(), self.statuses()
        release = self.lock(file)
        retries = storage.FACTORY.stats().storage_retries
        queue.enqueue(self.physical_read(file, 0, len(plain), pages, 0, len(plain)))
        queue.status(statuses, 0)
        queue.submit()
        storage.until(lambda: storage.FACTORY.stats().storage_retries > retries)
        self.assertTrue(xmem.release_frames(pages))
        c.memset(pages, 0xFF, c.sizeof(pages))
        self.assertEqual(xmem.memory_statistics().held_physical_pages, before.held_physical_pages + 4)
        release()
        storage.until(lambda: statuses.complete(0))
        self.assertEqual(statuses.result(0), OK)
        self.assertEqual(Span(address, 2 * PAGE).data(), plain[:2 * PAGE])
        storage.until(lambda: xmem.memory_statistics().held_physical_pages == before.held_physical_pages + 2)
        self.assertTrue(xmem.map_frames(address, 2))
        self.assertTrue(xmem.release_placeholder(address, 4))
        self.assert_same_backing(before)

    def test_invalid_page_lists_fail_their_request(self):
        pages, retired = self.frames(2), xmem.physical_frames(1)
        self.assertTrue(xmem.release_frames(retired))
        whole = Span(self.mapping(pages), 2 * PAGE)
        whole.fill(0x22)
        unknown = (c.c_size_t * 2)(pages[0], pages[1] + 1)
        file, queue = self.file(storage.noise(2 * PAGE)), self.queue()
        cases = {"no list": 0, "unaligned list": c.addressof(pages) + 4, "inaccessible list": 0x10000 - 8,
                 "retired page": c.addressof(retired), "unknown page": c.addressof(unknown)}
        for name, address in cases.items():
            with self.subTest(name):
                request = self.physical_read(file, 0, PAGE, pages, 1 if name == "unknown page" else 0, PAGE)
                request.destination = address
                queue.enqueue(request)
                self.assertEqual(self.finish(queue), abi.INVALID_ARGUMENT)
                failure = queue.error().first
                self.assertEqual((failure.command, failure.detail.request.destination), (0, address or None))
        queue.enqueue(self.physical_read(file, 0, PAGE, pages, 0, PAGE))
        self.assertEqual(self.finish(queue), OK)
        self.assertEqual(whole.data(), storage.noise(2 * PAGE)[:PAGE] + b"\x22" * PAGE)

    def test_cancelled_physical_reads_release_their_pages(self):
        before = xmem.memory_statistics()
        pages = xmem.physical_frames(3)
        file, queue, statuses = self.file(storage.noise(3 * PAGE)), self.queue(), self.statuses()
        release = self.lock(file)
        retries = storage.FACTORY.stats().storage_retries
        for tag in (1, 1, 3):
            queue.enqueue(self.physical_read(file, 0, 3 * PAGE, pages, 0, 3 * PAGE, tag=tag))
        queue.status(statuses, 0)
        queue.submit()
        storage.until(lambda: storage.FACTORY.stats().storage_retries > retries)
        queue.cancel(1, 1)
        storage.until(lambda: statuses.complete(0))
        release()
        self.assertEqual((statuses.result(0), queue.error().count), (OK, 0))
        self.assertTrue(xmem.release_frames(pages))
        storage.until(lambda: xmem.memory_statistics().held_physical_pages == before.held_physical_pages)
        self.assert_same_backing(before)

    def test_large_physical_destinations_keep_order_under_pressure(self):
        count = 640
        plain = storage.noise(1 << 20) * (count // 16)
        packed = zlib.compress(plain, 1)
        file, queue = self.file(packed), self.queue()
        lists = [self.scattered(count) for _ in range(2)]
        for pages in lists:
            queue.enqueue(self.physical_read(file, 0, len(packed), pages, 0, len(plain), abi.ZLIB))
        self.assertEqual(self.finish(queue), OK)
        for pages in lists:
            self.assertEqual(Span(self.mapping(pages), len(plain)).data(), plain)

    def test_concurrent_queues_return_all_retained_pages(self):
        plain = storage.text(2 * PAGE)
        packed = zlib.compress(plain)
        file, before, problems = self.file(packed), xmem.memory_statistics(), []

        def session():
            for turn in range(12):
                pages = xmem.physical_frames(5)
                queue = abi.Queue(storage.FACTORY.create_queue1()[1])
                for start in (0, 64, PAGE - 1):
                    queue.enqueue(self.physical_read(file, 0, len(packed), pages, start, len(plain), abi.ZLIB))
                if turn % 2:
                    queue.close()
                elif self.finish(queue) or queue.error().count:
                    problems.append(turn)
                queue.release()
                xmem.release_frames(pages)

        sessions = [threading.Thread(target=session) for _ in range(6)]
        for item in sessions:
            item.start()
        for item in sessions:
            item.join()
        self.assertEqual(problems, [])
        storage.until(lambda: xmem.memory_statistics().held_physical_pages == before.held_physical_pages)
        self.assert_same_backing(before)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("dll_directory", type=Path)
    parser.add_argument("--repeat", type=int, default=1)
    arguments = parser.parse_args()
    directory = arguments.dll_directory.resolve(strict=True)
    storage.faulthandler.dump_traceback_later(240, exit=True)
    xmem.XMEM = c.WinDLL(str(directory / "xmem.dll"), use_last_error=True)
    storage.FACTORY = abi.Factory(c.WinDLL(str(directory / "xcrdapi.dll")))
    passed = True
    for _ in range(arguments.repeat):
        suite = unittest.defaultTestLoader.loadTestsFromTestCase(StorageMemoryCheck)
        passed &= unittest.TextTestRunner(verbosity=2 if arguments.repeat == 1 else 1).run(suite).wasSuccessful()
    raise SystemExit(0 if passed else 1)
