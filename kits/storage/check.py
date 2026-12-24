import argparse
import ctypes as c
import faulthandler
import os
from pathlib import Path
import random
import subprocess
import tempfile
import threading
import time
import unittest
import zlib

import abi
from abi import (AUTO_SUBMIT_DISABLED, FILE_SOURCE, HIGH, LOW, MEMORY, MEMORY_SOURCE, NORMAL, OK, PENDING, REALTIME,
                 ZLIB)

MIB = 1 << 20
STAGING_BYTES = 16 * MIB
CPUS = os.cpu_count() or 1
BULK_WORKERS = min(max((CPUS + 1) // 2, 6), 9) - 1
WORKER_BYTES = (BULK_WORKERS + 1) * (320 << 10)
GUARD = b"\xa5" * 64
FACTORY = None


def until(condition, seconds=10):
    deadline = time.monotonic() + seconds
    while not condition():
        if time.monotonic() > deadline:
            raise AssertionError("the expected state was not reached")
        time.sleep(0.0005)


def noise(size, seed=1):
    return random.Random(seed).randbytes(size)


def text(size, seed=1):
    words = [noise(random.Random(seed + index).randrange(3, 40), seed + index) for index in range(64)]
    picker = random.Random(seed)
    chunks, length = [], 0
    while length < size:
        chunks.append(picker.choice(words))
        length += len(chunks[-1])
    return b"".join(chunks)[:size]


class Target:
    def __init__(self, size):
        self.size = size
        self.buffer = c.create_string_buffer(size + 2 * len(GUARD))
        self.address = c.addressof(self.buffer) + len(GUARD)
        c.memmove(self.buffer, GUARD, len(GUARD))
        c.memmove(self.address + size, GUARD, len(GUARD))

    def data(self):
        assert self.buffer[:len(GUARD)] == GUARD
        assert c.string_at(self.address + self.size, len(GUARD)) == GUARD
        return c.string_at(self.address, self.size)


class StorageCase(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.directory = Path(directory.name)
        self.files = 0

    def file(self, content):
        path = self.directory / f"synthetic-{self.files}.bin"
        self.files += 1
        path.write_bytes(content)
        result, out = FACTORY.open_file(path)
        self.assertEqual(result, OK)
        file = abi.StorageFile(out)
        file.path = str(path)
        self.addCleanup(file.release)
        return file

    def queue(self, source=FILE_SOURCE, capacity=128, priority=NORMAL, options=0):
        result, out = FACTORY.create_queue1(source, capacity, priority, options, b"synthetic")
        self.assertEqual(result, OK)
        queue = abi.Queue(out)
        self.addCleanup(queue.release)
        return queue

    def memory_queue(self, capacity=128):
        return self.queue(MEMORY_SOURCE, capacity, REALTIME)

    def statuses(self, capacity=16):
        result, out = FACTORY.create_status_array(capacity)
        self.assertEqual(result, OK)
        array = abi.StatusArray(out)
        self.addCleanup(array.release)
        return array

    def lock(self, file, offset=0, length=1):
        lock = abi.RangeLock(file, offset, length)
        released = threading.Event()

        def release():
            if not released.is_set():
                released.set()
                lock.release()

        self.addCleanup(release)
        return release

    def occupy_bulk_workers(self):
        file = self.file(noise(4096))
        unlock = self.lock(file)
        entered, gates = [], [threading.Event() for _ in range(BULK_WORKERS)]
        for gate in gates:
            queue, fence = self.queue(priority=HIGH), abi.Fence()
            queue.fence = fence
            fence.on_signal = lambda _, gate=gate: (entered.append(gate), gate.wait(60))
            queue.enqueue(read(file, 0, 16, Target(16)))
            queue.signal(fence.pointer, 1)
            queue.submit()

        def release():
            for gate in gates:
                gate.set()

        self.addCleanup(release)
        unlock()
        until(lambda: len(entered) == BULK_WORKERS)
        return gates, release

    def finish(self, queue, statuses=None, index=0):
        statuses = statuses or self.statuses()
        queue.status(statuses, index)
        queue.submit()
        until(lambda: statuses.complete(index))
        return statuses.result(index)


def read(file, offset, size, target, options=0, tag=0, name=None):
    request = abi.Request(options=options, destination=target.address, destination_size=target.size,
                          source=file.pointer, file_offset=offset, source_size=size, tag=tag, name=name)
    request.keep = target
    return request


def copy(source, target, options=0, tag=0, name=None):
    request = abi.Request(options=options | MEMORY, destination=target.address, destination_size=target.size,
                          source=c.cast(c.c_char_p(source), abi.PTR), source_size=len(source), tag=tag, name=name)
    request.keep = source, target
    return request


class DataCheck(StorageCase):
    def test_structures_match_the_guest_layout(self):
        sizes = {abi.Request: 72, abi.QueueDesc: 24, abi.QueueDesc1: 32, abi.QueueInfo: 32, abi.QueueInfo1: 40,
                 abi.ErrorRecord: 656, abi.PriorityStats: 48, abi.Stats: 256}
        self.assertEqual({kind: c.sizeof(kind) for kind in sizes}, sizes)

    def test_uncompressed_file_reads(self):
        content = noise(9 * MIB + 77)
        file, queue = self.file(content), self.queue()
        ranges = [(0, 1), (1, 4095), (4096, 4096), (13, 4 * MIB), (5, 4 * MIB + 1), (0, len(content)),
                  (len(content) - 3, 3)]
        targets = [Target(size) for _, size in ranges]
        for (offset, size), target in zip(ranges, targets):
            queue.enqueue(read(file, offset, size, target))
        self.assertEqual(self.finish(queue), OK)
        for (offset, size), target in zip(ranges, targets):
            self.assertEqual(target.data(), content[offset:offset + size])

    def test_offsets_beyond_four_gibibytes(self):
        path = self.directory / "sparse.bin"
        path.touch()
        subprocess.run(["fsutil", "sparse", "setflag", str(path)], capture_output=True, check=True)
        with path.open("r+b") as stream:
            stream.seek((4 << 30) + 16)
            stream.write(b"beyond the low offset word")
        result, out = FACTORY.open_file(path)
        self.assertEqual(result, OK)
        file, queue, target = abi.StorageFile(out), self.queue(), Target(26)
        self.addCleanup(file.release)
        queue.enqueue(read(file, (4 << 30) + 16, 26, target))
        self.assertEqual(self.finish(queue), OK)
        self.assertEqual(target.data(), b"beyond the low offset word")

    def test_compressed_file_reads(self):
        cases = [(b"x", 9), (text(65536), 1), (text(3 * MIB, 2), 6), (bytes(33 * MIB), 9),
                 (noise(4 * MIB, 3), 1), (noise(9 * MIB + 5, 4), 0), (text(70000, 5), 0)]
        content, entries = bytearray(), []
        for plain, level in cases:
            content += bytes(-len(content) % 16)
            packed = zlib.compress(plain, level)
            entries.append((len(content), len(packed)))
            content += packed
        file, queue = self.file(bytes(content)), self.queue()
        targets = [Target(len(plain)) for plain, _ in cases]
        for (offset, size), target in zip(entries, targets):
            queue.enqueue(read(file, offset, size, target, ZLIB))
        self.assertEqual(self.finish(queue), OK)
        for (plain, _), target in zip(cases, targets):
            self.assertEqual(target.data(), plain)

    def test_stream_boundaries_at_the_staging_block(self):
        block = 4 * MIB
        for delta in (-1, 0, 1, 2, 5):
            size = block + delta
            plain = noise(size - 11 - 5 * (size // 65535), 6)
            packed = zlib.compress(plain, 0)
            padding = b"\0" * 7
            file, queue, target = self.file(packed + padding), self.queue(), Target(len(plain))
            queue.enqueue(read(file, 0, len(packed), target, ZLIB))
            with self.subTest(packed=len(packed) - block):
                self.assertEqual(self.finish(queue), OK)
                self.assertEqual(target.data(), plain)
        padded = zlib.compress(text(5000)) + padding
        file, queue, target = self.file(padded), self.queue(), Target(5000)
        queue.enqueue(read(file, 0, len(padded), target, ZLIB))
        self.assertEqual(self.finish(queue), OK)
        self.assertEqual(target.data(), text(5000))

    def test_memory_sources(self):
        queue = self.memory_queue()
        plain, large = text(3 * MIB + 9, 7), noise(2 * MIB + 3, 8)
        inflated, copied, small = Target(len(plain)), Target(len(large)), Target(1)
        requests = [copy(zlib.compress(plain), inflated, ZLIB), copy(large, copied), copy(b"z", small)]
        for request in requests:
            queue.enqueue(request)
        self.assertEqual(self.finish(queue), OK)
        self.assertEqual((inflated.data(), copied.data(), small.data()), (plain, large, b"z"))

    def test_damaged_streams_fail_within_the_destination(self):
        plain = text(200000, 9)
        packed = zlib.compress(plain)
        checksum = packed[:-1] + bytes([packed[-1] ^ 1])
        cases = {"truncated": (packed[:-5], 0), "one byte": (packed[:1], 0), "checksum": (checksum, 0),
                 "header": (b"\x79" + packed[1:], 0), "raw data": (noise(5000), 0),
                 "short destination": (packed, -1), "long destination": (packed, 1)}
        for name, (stream, delta) in cases.items():
            for kind in ("file", "memory"):
                with self.subTest(name, source=kind):
                    before = FACTORY.stats()
                    target = Target(len(plain) + delta)
                    if kind == "file":
                        queue = self.queue()
                        queue.enqueue(read(self.file(stream), 0, len(stream), target, ZLIB))
                    else:
                        queue = self.memory_queue()
                        queue.enqueue(copy(stream, target, ZLIB))
                    self.assertEqual(self.finish(queue), abi.INVALID_DATA)
                    target.data()
                    after = FACTORY.stats()
                    self.assertEqual(after.decompression_errors - before.decompression_errors, 1)
                    self.assertEqual(after.errors - before.errors, 1)


class QueueCheck(StorageCase):
    def test_creation_validates_descriptors(self):
        invalid = [dict(capacity=127), dict(capacity=8193), dict(priority=3), dict(priority=-2), dict(source=2),
                   dict(source=MEMORY_SOURCE, priority=HIGH), dict(options=2)]
        for arguments in invalid:
            with self.subTest(**arguments):
                result, out = FACTORY.create_queue1(**arguments)
                self.assertEqual((result, out.value), (abi.INVALID_ARGUMENT, None))
        self.assertEqual(FACTORY.create_status_array(0)[0], abi.INVALID_ARGUMENT)
        result, out = FACTORY.create_queue(capacity=8192, priority=LOW, name=b"legacy")
        self.assertEqual(result, OK)
        queue = abi.Queue(out)
        info = queue.info()
        self.assertEqual((info.desc.capacity, info.desc.priority, info.desc.name), (8192, LOW, b"legacy"))
        self.assertEqual((info.empty_slots, info.until_auto_submit), (8191, 4096))
        for iid, expected in ((abi.SYNTHETIC_IID, OK), (abi.UNKNOWN_IID, OK), (abi.FILE_IID, abi.NO_INTERFACE)):
            result, same = queue.query(iid)
            self.assertEqual((result, same.value), (expected, out.value if expected == OK else None))
            if expected == OK:
                self.assertEqual(queue.release(), 1)
        self.assertEqual(queue.release(), 0)

    def test_request_validation_reports_each_failure_in_order(self):
        file, target, source = self.file(noise(4096)), Target(64), noise(64)
        invalid = {
            "reserved bits": dict(options=1 << 24), "swizzle range": dict(options=5 << 5),
            "bcpack range": dict(options=8 << 1), "wrong source": dict(options=MEMORY),
            "no file": dict(source=None), "foreign file": dict(source=self.statuses().pointer),
            "no destination": dict(destination=None), "empty source": dict(source_size=0),
            "empty destination": dict(destination_size=0), "size mismatch": dict(source_size=63),
            "unaligned stream": dict(options=ZLIB, file_offset=8), "offset overflow": dict(file_offset=(1 << 63) - 8),
            "destination limit": dict(options=ZLIB, destination_size=(1 << 30) + 1),
        }
        unsupported = {"bcpack": dict(options=7 << 1), "swizzle": dict(options=1 << 5),
                       "physical destination": dict(options=1 << 21)}
        queue = self.queue()
        for cases, expected in ((invalid, abi.INVALID_ARGUMENT), (unsupported, abi.NOT_IMPLEMENTED)):
            for name, fields in cases.items():
                with self.subTest(name):
                    request = read(file, 0, 64, target, name=name.encode())
                    for field, value in fields.items():
                        setattr(request, field, value)
                    queue.enqueue(request)
                    self.assertEqual(self.finish(queue), expected)
                    record = queue.error()
                    self.assertEqual((record.count, record.first.hresult, record.first.command), (1, expected, 0))
                    self.assertEqual(record.first.detail.request.name, name.encode())
        self.assertEqual(target.data(), bytes(64))
        queue = self.memory_queue()
        overlap = copy(source, target)
        overlap.source = target.address + 63
        physical = copy(source, target, 1 << 23)
        for request, expected in ((overlap, abi.INVALID_ARGUMENT), (physical, abi.NOT_IMPLEMENTED)):
            queue.enqueue(request)
            self.assertEqual(self.finish(queue), expected)

    def test_inaccessible_ranges_fail_without_stopping_the_queue(self):
        page, reserve, commit, read_only = 4096, 0x2000, 0x1000, 2
        address = abi.kernel.VirtualAlloc(None, 3 * page, reserve, 1)
        self.addCleanup(abi.kernel.VirtualFree, address, 0, 0x8000)
        self.assertTrue(abi.kernel.VirtualAlloc(address, page, commit, 4))
        self.assertTrue(abi.kernel.VirtualAlloc(address + 2 * page, page, commit, read_only))
        plain, scratch = noise(2 * page), Target(2 * page)
        packed = zlib.compress(plain)
        partial, constant = Target(1), Target(1)
        partial.address, partial.size = address, 2 * page
        constant.address, constant.size = address + 2 * page, page
        file, queue, memory = self.file(packed), self.queue(), self.memory_queue()
        unreadable = copy(plain, scratch)
        unreadable.source = address
        packed_page = zlib.compress(plain[:page])
        cases = [(queue, read(file, 0, len(packed), partial, ZLIB)), (queue, read(file, 0, 2 * page, partial)),
                 (queue, read(file, 0, page, constant)), (memory, copy(plain, partial)),
                 (memory, copy(packed, partial, ZLIB)), (memory, copy(packed_page, constant, ZLIB)),
                 (memory, unreadable)]
        for index, (target, request) in enumerate(cases):
            with self.subTest(index):
                target.enqueue(request)
                self.assertEqual(self.finish(target), abi.NO_ACCESS)
        readable = Target(page)
        request = copy(bytes(page), readable)
        request.source = address + 2 * page
        memory.enqueue(request)
        self.assertEqual((self.finish(memory), readable.data()), (OK, bytes(page)))

    def test_nothing_starts_before_submission(self):
        file, queue, statuses = self.file(noise(4096)), self.queue(), self.statuses()
        target = Target(4096)
        queue.enqueue(read(file, 0, 4096, target))
        queue.status(statuses, 0)
        time.sleep(0.05)
        self.assertFalse(statuses.complete(0))
        self.assertEqual(statuses.result(0), PENDING)
        self.assertEqual(target.data(), bytes(4096))
        info = queue.info1()
        self.assertEqual((info.empty_slots, info.until_auto_submit), (125, 62))
        queue.submit()
        until(lambda: statuses.complete(0))
        self.assertEqual(target.data(), noise(4096))
        until(lambda: queue.info().empty_slots == 127)
        self.assertEqual(queue.info().until_auto_submit, 64)

    def test_half_of_the_capacity_submits_automatically(self):
        queue, statuses = self.queue(), self.statuses(128)
        for index in range(63):
            queue.status(statuses, index)
        self.assertEqual(queue.info().until_auto_submit, 1)
        self.assertFalse(statuses.complete(0))
        queue.status(statuses, 63)
        until(lambda: statuses.complete(63))
        manual = self.queue(options=AUTO_SUBMIT_DISABLED)
        for index in range(127):
            manual.status(statuses, index)
        time.sleep(0.02)
        self.assertFalse(statuses.complete(0))
        info = manual.info1()
        self.assertEqual((info.desc.options, info.empty_slots, info.until_auto_submit), (1, 0, 0))
        blocked = threading.Thread(target=manual.status, args=(statuses, 127))
        blocked.start()
        blocked.join(0.1)
        self.assertTrue(blocked.is_alive())
        manual.submit()
        blocked.join(10)
        self.assertFalse(blocked.is_alive())
        self.assertTrue(statuses.complete(126))
        self.assertFalse(statuses.complete(127))
        manual.submit()
        until(lambda: statuses.complete(127))

    def test_notifications_follow_the_queue_order(self):
        file = self.file(noise(8 * MIB))
        queue, statuses, fence = self.queue(capacity=1024), self.statuses(300), abi.Fence()
        early = []
        fence.on_signal = lambda value: early.append(value) if not all(
            statuses.complete(index) for index in range(value)) or statuses.complete(value) else None
        targets = [Target(1 + (index * 7919) % (256 << 10)) for index in range(300)]
        for index, target in enumerate(targets):
            queue.enqueue(read(file, index, target.size, target))
            queue.signal(fence.pointer, index)
            queue.status(statuses, index)
        event = abi.Event()
        self.addCleanup(event.close)
        queue.event(event.handle)
        self.assertFalse(event.wait())
        queue.submit()
        self.assertTrue(event.wait(10000))
        self.assertEqual(fence.values, list(range(300)))
        self.assertEqual(early, [])
        self.assertTrue(all(statuses.result(index) == OK for index in range(300)))
        until(lambda: fence.references == 1)
        content = noise(8 * MIB)
        self.assertTrue(all(target.data() == content[index:index + target.size]
                            for index, target in enumerate(targets)))

    def test_later_notifications_wait_for_a_stalled_read(self):
        file, queue, statuses = self.file(noise(8192)), self.queue(), self.statuses()
        release = self.lock(file)
        first, second = Target(4096), Target(4096)
        queue.enqueue(read(file, 0, 4096, first))
        queue.status(statuses, 0)
        queue.enqueue(read(file, 4096, 4096, second))
        queue.status(statuses, 1)
        queue.submit()
        until(lambda: second.data() == noise(8192)[4096:])
        self.assertFalse(statuses.complete(0) or statuses.complete(1))
        release()
        until(lambda: statuses.complete(1))
        self.assertEqual((statuses.result(0), statuses.result(1)), (OK, OK))
        self.assertEqual(first.data(), noise(8192)[:4096])

    def test_failures_reach_only_the_next_notification(self):
        file, queue, statuses, fence = self.file(noise(4096)), self.queue(), self.statuses(), abi.Fence()
        good = Target(64)
        past_end, unsupported = read(file, 4090, 64, Target(64), tag=5, name=b"past end"), read(
            file, 0, 64, Target(64), 2)
        event = queue.error_event()
        self.addCleanup(event.close)
        for request in (past_end, unsupported, read(file, 0, 64, good)):
            queue.enqueue(request)
        queue.status(statuses, 0)
        queue.enqueue(read(file, 0, 64, good))
        queue.status(statuses, 1)
        queue.enqueue(unsupported)
        queue.signal(fence.pointer, 9)
        queue.status(statuses, 2)
        self.assertFalse(event.wait())
        self.assertEqual(self.finish(queue, statuses, 3), OK)
        self.assertEqual([statuses.result(index) for index in range(4)], [abi.END_OF_FILE, OK, OK, OK])
        self.assertEqual((fence.values, good.data()), ([9], noise(4096)[:64]))
        self.assertTrue(event.wait())
        record = queue.error()
        self.assertEqual((record.count, record.first.hresult, record.first.command), (3, abi.END_OF_FILE, 0))
        detail = record.first.detail.request
        self.assertEqual((detail.name, detail.tag, detail.file_offset, detail.source_size, detail.destination_size),
                         (b"past end", 5, 4090, 64, 64))
        self.assertEqual((detail.filename, detail.destination), (file.path, past_end.destination))
        self.assertFalse(event.wait())
        empty = queue.error()
        self.assertEqual((empty.count, empty.first.command), (0, -1))

    def test_invalid_notifications_are_recorded(self):
        queue, statuses, rejected = self.queue(), self.statuses(4), abi.Fence(abi.UNEXPECTED)
        queue.status(None, 7)
        queue.status(statuses, 4)
        queue.signal(None, 3)
        queue.signal(rejected.pointer, 4)
        queue.event(None)
        self.assertEqual(self.finish(queue, statuses), OK)
        record = queue.error()
        self.assertEqual((record.count, record.first.command, record.first.detail.status.index), (5, 1, 7))
        queue.signal(rejected.pointer, 6)
        self.assertEqual(self.finish(queue, statuses), OK)
        record = queue.error()
        self.assertEqual((record.count, record.first.command, record.first.hresult), (1, 2, abi.UNEXPECTED))
        signal = record.first.detail.signal
        self.assertEqual((signal.fence, signal.value), (rejected.pointer.value, 6))

    def test_cancellation_covers_every_state(self):
        file, queue, statuses = self.file(noise(8192)), self.queue(), self.statuses()
        release = self.lock(file)
        running, waiting, kept = Target(4096), Target(4096), Target(4096)
        retries = FACTORY.stats().storage_retries
        queue.enqueue(read(file, 0, 4096, running, tag=0x1100))
        queue.submit()
        until(lambda: FACTORY.stats().storage_retries > retries)
        queue.enqueue(read(file, 0, 4096, waiting, tag=0x1101))
        queue.enqueue(read(file, 4096, 4096, kept, tag=0x2201))
        queue.status(statuses, 0)
        queue.cancel(0xFF00, 0x1100)
        after = Target(4096)
        queue.enqueue(read(file, 4096, 4096, after, tag=0x1102))
        self.assertEqual(self.finish(queue, statuses, 1), OK)
        self.assertEqual(statuses.result(0), OK)
        self.assertEqual((running.data(), waiting.data()), (bytes(4096),) * 2)
        self.assertEqual((kept.data(), after.data()), (noise(8192)[4096:],) * 2)
        self.assertEqual(queue.error().count, 0)
        release()

    def test_transient_read_errors_are_retried(self):
        content = noise(5 * MIB)
        packed = zlib.compress(content, 0)
        for stored, options in ((content, 0), (packed, ZLIB)):
            with self.subTest(options=options):
                file, queue, statuses, target = self.file(stored), self.queue(), self.statuses(), Target(len(content))
                before = FACTORY.stats()
                release = self.lock(file, len(stored) - 1)
                queue.enqueue(read(file, 0, len(stored), target, options))
                queue.status(statuses, 0)
                queue.submit()
                until(lambda: FACTORY.stats().storage_retries > before.storage_retries + 1)
                self.assertEqual(FACTORY.stats().storage_pending, 1)
                self.assertFalse(statuses.complete(0))
                release()
                until(lambda: statuses.complete(0))
                self.assertEqual((statuses.result(0), target.data()), (OK, content))
                self.assertEqual(FACTORY.stats().storage_errors, before.storage_errors)

    def test_persistent_read_errors_end_after_bounded_retries(self):
        file, queue = self.file(noise(4096)), self.queue()
        release = self.lock(file)
        before = FACTORY.stats()
        queue.enqueue(read(file, 0, 4096, Target(4096)))
        self.assertEqual(self.finish(queue), abi.LOCK_VIOLATION)
        after = FACTORY.stats()
        self.assertEqual((after.storage_retries - before.storage_retries, after.storage_errors - before.storage_errors),
                         (8, 1))
        release()

    def test_closing_a_queue_completes_its_entries(self):
        file, queue, statuses = self.file(noise(4096)), self.queue(), self.statuses()
        (_, release), target = self.occupy_bulk_workers(), Target(4096)
        queue.enqueue(read(file, 0, 4096, target))
        queue.status(statuses, 0)
        closing = threading.Thread(target=queue.close)
        closing.start()
        closing.join(0.05)
        self.assertTrue(closing.is_alive())
        release()
        closing.join(10)
        self.assertFalse(closing.is_alive())
        self.assertEqual((statuses.result(0), target.data()), (OK, noise(4096)))
        self.assertEqual(FACTORY.stats().priorities[NORMAL + 1].queues, 0)
        queue.status(statuses, 1)
        queue.submit()
        queue.close()
        self.assertFalse(statuses.complete(1))

    def test_closing_a_file_waits_for_its_reads(self):
        file, queue, statuses = self.file(noise(4096)), self.queue(), self.statuses()
        (_, release), target = self.occupy_bulk_workers(), Target(4096)
        queue.enqueue(read(file, 0, 4096, target))
        queue.status(statuses, 0)
        queue.submit()
        closing = threading.Thread(target=file.close)
        closing.start()
        closing.join(0.05)
        self.assertTrue(closing.is_alive())
        release()
        closing.join(10)
        until(lambda: statuses.complete(0))
        self.assertEqual((statuses.result(0), target.data()), (OK, noise(4096)))
        queue.enqueue(read(file, 0, 4096, target))
        self.assertEqual(self.finish(queue), abi.INVALID_HANDLE)


class PressureCheck(StorageCase):
    def test_staging_configuration(self):
        self.addCleanup(FACTORY.staging, STAGING_BYTES)
        for size in (0, 16, 20, 24, 28, 32):
            self.assertEqual(FACTORY.staging(size * MIB), OK)
        for size in (1, 15 * MIB, 17 * MIB, 36 * MIB):
            self.assertEqual(FACTORY.staging(size), abi.INVALID_ARGUMENT)
        result, out = FACTORY.create_queue1()
        self.assertEqual((result, FACTORY.staging(16 * MIB)), (OK, abi.UNEXPECTED))
        abi.Queue(out).release()
        self.assertEqual(FACTORY.staging(0), OK)
        plain, target = noise(4096), Target(4096)
        packed = zlib.compress(plain)
        file, queue, memory = self.file(plain + packed), self.queue(), self.memory_queue()
        queue.enqueue(read(file, 0, 4096, target))
        self.assertEqual((self.finish(queue), target.data()), (OK, plain))
        queue.enqueue(read(file, 4096, len(packed), target, ZLIB))
        self.assertEqual(self.finish(queue), abi.UNEXPECTED)
        inflated = Target(4096)
        memory.enqueue(copy(packed, inflated, ZLIB))
        self.assertEqual((self.finish(memory), inflated.data()), (OK, plain))

    def test_concurrent_streams_stay_within_the_staging_budget(self):
        plain = noise(5 * MIB)
        packed = zlib.compress(plain, 0)
        file, queue = self.file(packed), self.queue()
        release = self.lock(file)
        before = FACTORY.stats()
        targets = [Target(len(plain)) for _ in range(12)]
        for target in targets:
            queue.enqueue(read(file, 0, len(packed), target, ZLIB))
        queue.submit()
        until(lambda: FACTORY.stats().staging_stalls > before.staging_stalls)
        until(lambda: FACTORY.stats().storage_pending == 4)
        stats = FACTORY.stats()
        self.assertEqual(stats.memory, STAGING_BYTES + WORKER_BYTES)
        self.assertGreaterEqual(stats.decompression_pending, 5)
        self.assertEqual(stats.priorities[NORMAL + 1].pending, stats.decompression_pending)
        release()
        self.assertEqual(self.finish(queue), OK)
        self.assertTrue(all(target.data() == plain for target in targets))
        after = FACTORY.stats()
        self.assertLessEqual(after.max_memory, STAGING_BYTES + WORKER_BYTES)
        self.assertGreater(after.memory, WORKER_BYTES)
        self.assertEqual((after.storage_pending, after.decompression_pending), (0, 0))

    def test_priorities_share_bandwidth_by_weight(self):
        file, target = self.file(bytes(MIB)), Target(MIB)
        for low, high in ((LOW, NORMAL), (NORMAL, HIGH)):
            with self.subTest(low=low, high=high):
                gates, release = self.occupy_bulk_workers()
                slow, fast = self.queue(priority=low), self.queue(priority=high)
                slow_statuses, fence, observed = self.statuses(60), abi.Fence(), []
                fence.on_signal = lambda _: observed.append(sum(slow_statuses.complete(i) for i in range(60)))
                for index in range(60):
                    slow.enqueue(read(file, 0, MIB, target))
                    slow.status(slow_statuses, index)
                slow.submit()
                for _ in range(60):
                    fast.enqueue(read(file, 0, MIB, target))
                fast.signal(fence.pointer, 1)
                fast.submit()
                gates[0].set()
                self.assertEqual((self.finish(fast), self.finish(slow)), (OK, OK))
                release()
                print(f"STORAGE_PRIORITY slow={low} fast={high} fast_done=60 slow_done={observed[0]}")
                self.assertTrue(4 <= observed[0] <= 7, observed)

    def test_realtime_decompression_runs_beside_saturated_reads(self):
        _, release = self.occupy_bulk_workers()
        file, queue, statuses, target = self.file(noise(4096)), self.queue(priority=HIGH), self.statuses(), Target(64)
        queue.enqueue(read(file, 0, 64, target))
        queue.status(statuses, 0)
        queue.submit()
        memory, plain = self.memory_queue(), text(65536)
        inflated = Target(len(plain))
        memory.enqueue(copy(zlib.compress(plain), inflated, ZLIB))
        self.assertEqual((self.finish(memory), inflated.data()), (OK, plain))
        self.assertFalse(statuses.complete(0))
        release()
        until(lambda: statuses.complete(0))
        self.assertEqual(target.data(), noise(4096)[:64])

    def test_parallel_producers(self):
        plains = [text(200 + index * 5003, index) for index in range(40)]
        content, entries = bytearray(), []
        for plain in plains:
            content += bytes(-len(content) % 16)
            entries.append((len(content), len(zlib.compress(plain))))
            content += zlib.compress(plain)
        file, content = self.file(bytes(content)), bytes(content)
        before = FACTORY.stats()
        problems = []

        def produce(seed):
            picker = random.Random(seed)
            memory = seed % 4 == 3
            queue = self.memory_queue() if memory else self.queue(priority=(LOW, NORMAL, HIGH)[seed % 4])
            statuses, expected, targets, requests = self.statuses(), [], [], []
            for _ in range(400):
                index = picker.randrange(len(plains))
                offset, size = entries[index]
                packed = content[offset:offset + size]
                options = picker.choice((0, ZLIB))
                expected.append(plains[index] if options else packed)
                targets.append(Target(len(expected[-1])))
                requests.append(copy(packed, targets[-1], options) if memory else
                                read(file, offset, size, targets[-1], options))
                queue.enqueue(requests[-1])
            result = self.finish(queue, statuses)
            if result != OK or any(target.data() != data for target, data in zip(targets, expected)):
                problems.append(seed)

        threads = [threading.Thread(target=produce, args=(seed,)) for seed in range(8)]
        for thread in threads:
            thread.start()
        for thread in threads:
            thread.join()
        after = FACTORY.stats()
        self.assertEqual(problems, [])
        self.assertEqual([after.priorities[level].requests - before.priorities[level].requests for level in range(4)],
                         [800] * 4)
        self.assertEqual([level.pending for level in after.priorities], [0] * 4)
        self.assertEqual((after.errors, after.storage_errors), (before.errors, before.storage_errors))
        self.assertLessEqual(after.max_memory, STAGING_BYTES + WORKER_BYTES)

    def test_idle_factory_retains_only_worker_memory(self):
        def exercise():
            packed = zlib.compress(noise(MIB))
            result, out = FACTORY.open_file(self.write(packed))
            self.assertEqual(result, OK)
            file, queue, target = abi.StorageFile(out), abi.Queue(FACTORY.create_queue1()[1]), Target(MIB)
            statuses = abi.StatusArray(FACTORY.create_status_array(1)[1])
            queue.enqueue(read(file, 0, len(packed), target, ZLIB))
            self.assertEqual(self.finish(queue, statuses), OK)
            self.assertGreater(FACTORY.stats().memory, WORKER_BYTES)
            return queue, file, statuses

        for item in exercise():
            self.assertEqual(item.release(), 0)
        stats = FACTORY.stats()
        self.assertEqual((stats.memory, stats.files, [level.queues for level in stats.priorities]),
                         (WORKER_BYTES, 0, [0] * 4))
        self.assertGreater(stats.opened_files, 0)

    def write(self, content):
        path = self.directory / "owned.bin"
        path.write_bytes(content)
        return path


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("dll_directory", type=Path)
    parser.add_argument("--repeat", type=int, default=1)
    parser.add_argument("--timeout", type=int, default=240)
    arguments = parser.parse_args()
    faulthandler.dump_traceback_later(arguments.timeout, exit=True)
    FACTORY = abi.Factory(c.WinDLL(str(arguments.dll_directory.resolve(strict=True) / "xcrdapi.dll")))
    assert FACTORY.staging(STAGING_BYTES) == OK
    passed = True
    for _ in range(arguments.repeat):
        suite = unittest.defaultTestLoader.loadTestsFromModule(__import__("__main__"))
        passed &= unittest.TextTestRunner(verbosity=2 if arguments.repeat == 1 else 1).run(suite).wasSuccessful()
    raise SystemExit(0 if passed else 1)
