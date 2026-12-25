import argparse
import ctypes as c
from pathlib import Path
import struct
import time
import unittest

import check_views as views
import check_xmem as memory
from check_abi import HR, OUT, PTR, U32, U64, bind
from check_device import COMMAND_ALLOCATOR, COMMAND_QUEUE, FENCE, XBOX_GRAPHICS_LIST6, ListDescX, QueueDesc, method
from check_gpu_copy import Range


DIRECTORY = None
LANES = 64
HALF_BYTES = LANES * 4
TOTAL_BYTES = HALF_BYTES * 2
MASK = 0xFFFFFFFF
DIRECT = 0
COMPUTE = 2
COPY = 3
COMMON = 0
UNORDERED_ACCESS = 0x8
COPY_SOURCE = 0x800

SHADER = b"""
cbuffer Parameters : register(b0) { uint iterations; uint salt; uint offset; }
Buffer<uint> seeds : register(t0);
Buffer<uint> zeros : register(t1);
RWBuffer<uint> results : register(u0);

[numthreads(64, 1, 1)]
void main(uint3 id : SV_DispatchThreadID)
{
    uint value = seeds[id.x] ^ salt ^ zeros[id.x];
    [loop] for (uint step = 0; step < iterations; ++step) {
        value ^= value << 7;
        value ^= value >> 9;
        value += (step ^ id.x) | 1;
    }
    results[offset + id.x] = value;
}
"""

RAW_SOURCE_SHADER = SHADER.replace(b"Buffer<uint> seeds", b"ByteAddressBuffer seeds").replace(
    b"seeds[id.x]", b"seeds.Load(id.x * 4)",
)


def reference_values(seeds, iterations, salt):
    result = []
    for lane, seed in enumerate(seeds):
        value = seed ^ salt
        for step in range(iterations):
            value = (value ^ (value << 7)) & MASK
            value ^= value >> 9
            value = (value + ((step ^ lane) | 1)) & MASK
        result.append(value)
    return struct.pack(f"<{LANES}I", *result)


class GuestMemory:
    COVERAGE = 1024
    GUARD = 16
    OFFSETS = (16, 544)

    def __init__(self, test, private=False, *, private_bytes=memory.PAGE_BYTES):
        self.test = test
        memory.XMEM = test.modules[0]
        self.expected = b""
        if private:
            configure = memory.bind("SxngConfigureGraphicsAddressSpace", HR, c.POINTER(U64), c.POINTER(U64))
            test.assertEqual(configure(c.byref(U64()), c.byref(U64())), 0)
            allocate = memory.bind("XMemVirtualAlloc", PTR, PTR, memory.SIZE_T, U32, U64, U32)
            self.base = allocate(None, private_bytes, memory.MEM_RESERVE_COMMIT, 3,
                                 memory.PAGE_READWRITE)
            test.assertTrue(self.base)
            test.addCleanup(lambda: test.assertTrue(
                memory.WIN32.VirtualFree(self.base, 0, memory.MEM_RELEASE)))
            self.address = self.base + 128
            return
        self.base = memory.reserve_graphics(2)
        test.addCleanup(lambda: test.assertTrue(memory.release_placeholder(self.base, 2)))
        self.pages = memory.physical_frames(3)
        test.addCleanup(lambda: test.assertTrue(memory.release_frames(self.pages)))
        self.original = (memory.SIZE_T * 2)(self.pages[0], self.pages[1])
        self.replacement = (memory.SIZE_T * 2)(self.pages[0], self.pages[2])
        test.assertEqual(memory.map_frames(self.base, 2, self.original), self.base)
        test.addCleanup(lambda: test.assertEqual(memory.map_frames(self.base, 2), self.base))
        self.address = self.base + memory.PAGE_BYTES - 128

    def contents(self):
        return c.string_at(self.address - self.GUARD, self.COVERAGE + 2 * self.GUARD)

    def assert_unchanged(self):
        self.test.assertEqual(self.contents(), self.expected)

    def replace_and_restore(self):
        self.test.assertEqual(memory.map_frames(self.base, 2, self.replacement), self.base)
        self.test.assertEqual(memory.map_frames(self.base, 2, self.original), self.base)
        self.assert_unchanged()


class GuestPublication(GuestMemory):
    def __init__(self, test):
        super().__init__(test)
        self.capture, self.publish, self.cancel = memory.writeback_functions()
        self.token = None
        test.addCleanup(self.cancel_pending)

    def recapture(self):
        token = U64()
        self.test.assertEqual(self.capture(self.address, self.COVERAGE, c.byref(token)), 0)
        self.token = token.value

    def prepare(self):
        self.test.assertIsNone(self.token)
        c.memset(self.address - self.GUARD, 0xA7, self.COVERAGE + 2 * self.GUARD)
        self.recapture()
        c.memset(self.address + 400, 0xCC, 32)
        self.expected = self.contents()

    def deliver(self, data, stale):
        self.assert_unchanged()
        self.test.assertIn(len(data), (HALF_BYTES, TOTAL_BYTES))
        payload = c.create_string_buffer(data)
        intervals = [(offset, HALF_BYTES, c.addressof(payload) + index * HALF_BYTES)
                     for index, offset in enumerate(self.OFFSETS[:len(data) // HALF_BYTES])]
        spans = (memory.GraphicsWriteSpan * len(intervals))(*intervals)
        if stale:
            self.test.assertEqual(self.publish(self.token, spans, len(spans)), memory.INVALID_ARGUMENT)
            self.token = None
            self.assert_unchanged()
            self.recapture()
        self.test.assertEqual(self.publish(self.token, spans, len(spans)), 0)
        self.token = None
        expected = bytearray(self.expected)
        for index, (offset, length, _) in enumerate(intervals):
            start = offset + self.GUARD
            expected[start:start + length] = data[index * HALF_BYTES:index * HALF_BYTES + length]
        self.test.assertEqual(self.contents(), expected)

    def cancel_pending(self):
        if self.token is not None:
            self.cancel(self.token)
            self.token = None


class GpuReadback(views.DescriptorCompute):
    def setUp(self):
        views.DIRECTORY = DIRECTORY
        super().setUp()

    def queue_and_list(self, kind, queue=None):
        if queue is None:
            queue = self.create_object(8, COMMAND_QUEUE, (PTR,), c.byref(QueueDesc(kind, 0, 0, 1)))
        allocator = self.create_object(9, COMMAND_ALLOCATOR, (U32,), kind)
        commands = self.create_object(
            73, XBOX_GRAPHICS_LIST6, (PTR, PTR, PTR),
            c.byref(ListDescX(kind, 6, 1, 0)), allocator, None,
        )
        return queue, allocator, commands

    def transition(self, commands, resource, before, after):
        transition = views.Transition(0, 0, resource, 0xFFFFFFFF, before, after)
        self.assertEqual(method(commands, 26, U32, U32, PTR)(commands, 1, c.byref(transition)), 0)

    def reset_commands(self, allocator, commands):
        self.assertEqual(method(allocator, 8, HR)(allocator), 0)
        self.assertEqual(method(commands, 10, HR, PTR, PTR)(commands, allocator, None), 0)

    def signal(self, queue, fence, value):
        self.assertEqual(method(queue, 16, HR, PTR, U64)(queue, fence, value), 0)

    def read(self, resource, length):
        mapped = PTR()
        self.assertEqual(method(resource, 8, HR, U32, PTR, OUT)(
            resource, 0, c.byref(Range(0, length)), c.byref(mapped),
        ), 0)
        self.assertTrue(mapped.value)
        try:
            return c.string_at(mapped, length)
        finally:
            method(resource, 9, None, U32, PTR)(resource, 0, c.byref(Range(0, 0)))

    def exercise(self, separate_queues, guest_publication=False):
        root = self.root_signature()
        shader = views.compile_shader(SHADER)
        pipeline_desc = views.ComputeDesc(root, c.addressof(shader), len(shader) - 1)
        pipeline = self.create_object(11, views.PIPELINE, (PTR,), c.byref(pipeline_desc))
        constants = self.buffer(256, 2, 0xAC3)
        seeds_buffer = self.buffer(HALF_BYTES, 2, 0xAC3)
        output = self.buffer(TOTAL_BYTES, 1, COMMON, flags=4)
        download = self.buffer(TOTAL_BYTES, 3, 0x400)
        seeds = [(0x632BE59B ^ (index * 0x5BD1E995)) & MASK for index in range(LANES)]
        self.write_upload(seeds_buffer, 0, struct.pack(f"<{LANES}I", *seeds))

        heap = self.heap(4, True)
        scratch = (U64 * 16)()
        start = c.addressof(scratch)
        table = method(heap, 10, views.ADDRESS)(heap)
        gpu_address = method(constants, 11, U64)(constants)
        cbv = (U32 * 4)(gpu_address & MASK, gpu_address >> 32, 256, 0)
        srv = (U32 * 10)(views.R32_UINT, views.BUFFER, views.DEFAULT_COMPONENT_MAPPING, 0, 0, 0, LANES)
        uav = (U32 * 10)(views.R32_UINT, views.BUFFER, 0, 0, LANES * 2)
        method(self.device, 17, None, PTR, views.ADDRESS)(self.device, c.byref(cbv), start)
        create_srv = method(self.device, 18, None, PTR, PTR, views.ADDRESS)
        create_srv(self.device, seeds_buffer, c.byref(srv), start + views.STRIDE)
        create_srv(self.device, None, c.byref(srv), start + 2 * views.STRIDE)
        method(self.device, 19, None, PTR, PTR, PTR, views.ADDRESS)(
            self.device, output, None, c.byref(uav), start + 3 * views.STRIDE,
        )
        method(self.device, 24, None, U32, views.ADDRESS, views.ADDRESS, U32)(
            self.device, 4, table, start, 0,
        )

        producer_queue, producer_allocator, producer = self.queue_and_list(COMPUTE if separate_queues else DIRECT)
        consumer_queue, consumer_allocator, consumer = self.queue_and_list(
            COPY if separate_queues else DIRECT, None if separate_queues else producer_queue,
        )
        gate = self.create_object(36, FENCE, (U64, U32), 0, 0)
        written = self.create_object(36, FENCE, (U64, U32), 0, 0)
        finished = self.create_object(36, FENCE, (U64, U32), 0, 0)
        kernel = c.WinDLL("kernel32", use_last_error=True)
        event = bind(kernel, "CreateEventW", PTR, PTR, c.c_int, c.c_int, c.c_wchar_p)(None, 0, 0, None)
        self.assertTrue(event, c.get_last_error())
        self.addCleanup(bind(kernel, "CloseHandle", c.c_int, PTR), event)
        wait_event = bind(kernel, "WaitForSingleObject", U32, PTR, U32)
        publication = GuestPublication(self) if guest_publication else None

        previous = [None, None]
        for turn in range(1, 9):
            if turn > 1:
                self.reset_commands(producer_allocator, producer)
                self.reset_commands(consumer_allocator, consumer)
            half = (turn - 1) & 1
            iterations = 9000 + turn * 97
            salt = (0x94D049BB * turn) & MASK
            self.write_upload(constants, 0, struct.pack("<III", iterations, salt, half * LANES))
            previous[half] = reference_values(seeds, iterations, salt)
            stale = publication is not None and turn == 8
            if publication is not None:
                publication.prepare()

            self.transition(producer, output, COMMON, UNORDERED_ACCESS)
            method(producer, 25, None, PTR)(producer, pipeline)
            method(producer, 32, None, U32, PTR)(producer, 1, (PTR * 1)(heap))
            method(producer, 33, None, PTR)(producer, root)
            method(producer, 35, None, U32, views.ADDRESS)(producer, 0, table)
            method(producer, 14, None, U32, U32, U32)(producer, 1, 1, 1)
            self.transition(producer, output, UNORDERED_ACCESS, COMMON if separate_queues else COPY_SOURCE)
            self.assertEqual(method(producer, 9, HR)(producer), 0)

            length = HALF_BYTES if turn == 1 else TOTAL_BYTES
            method(consumer, 15, None, PTR, U64, PTR, U64, U64)(consumer, download, 0, output, 0, length)
            if not separate_queues:
                self.transition(consumer, output, COPY_SOURCE, COMMON)
            self.assertEqual(method(consumer, 9, HR)(consumer), 0)

            self.assertEqual(method(producer_queue, 17, HR, PTR, U64)(producer_queue, gate, turn), 0)
            try:
                if separate_queues:
                    method(producer_queue, 10, None, U32, PTR)(producer_queue, 1, (PTR * 1)(producer))
                    self.signal(producer_queue, written, turn)
                    self.assertEqual(method(consumer_queue, 17, HR, PTR, U64)(consumer_queue, written, turn), 0)
                    method(consumer_queue, 10, None, U32, PTR)(consumer_queue, 1, (PTR * 1)(consumer))
                else:
                    method(producer_queue, 10, None, U32, PTR)(producer_queue, 2, (PTR * 2)(producer, consumer))
                self.signal(consumer_queue, finished, turn)
                self.assertEqual(method(finished, 9, HR, U64, PTR)(finished, turn, event), 0)
                self.assertEqual(wait_event(event, 10), 258, f"readback finished before producer gate, turn {turn}")
                if turn == 1:
                    for allocator in (producer_allocator, consumer_allocator):
                        self.assertEqual(method(allocator, 8, HR)(allocator) & MASK, 0x80070057)
                    execute = method(producer_queue, 10, None, U32, PTR)
                    self.assert_diagnostic(execute, producer_queue, 1, (PTR * 1)(producer))
                if publication is not None:
                    publication.assert_unchanged()
                    if stale:
                        publication.replace_and_restore()
            finally:
                self.assertEqual(method(gate, 10, HR, U64)(gate, turn), 0)
            self.assertEqual(wait_event(event, 10000), 0, f"GPU fence did not complete, turn {turn}")
            self.assertEqual(method(finished, 8, U64)(finished), turn)
            actual = self.read(download, length)
            self.assertEqual(actual, b"".join(block for block in previous if block is not None),
                             f"GPU readback data mismatch, turn {turn}")
            if publication is not None:
                publication.deliver(actual, stale)
            self.assertEqual(method(self.device, 37, HR)(self.device), 0)

    def test_shader_write_and_readback_in_one_queue(self):
        self.exercise(False)

    def test_shader_write_and_readback_across_compute_and_copy_queues(self):
        self.exercise(True)

    def test_guest_publication_from_completed_direct_queue_readback(self):
        self.exercise(False, guest_publication=True)

    def test_guest_publication_from_completed_cross_queue_readback(self):
        self.exercise(True, guest_publication=True)

    def exercise_completion_values(self, remap, private=False):
        guest = GuestMemory(self, private=private)
        c.memset(guest.address - guest.GUARD, 0xA7, guest.COVERAGE + 2 * guest.GUARD)
        guest.expected = guest.contents()
        queue, allocator, first = self.queue_and_list(DIRECT)
        _, _, second = self.queue_and_list(DIRECT, queue=queue)
        write32 = method(first, 71, None, U64, U32, U32, U32)
        write64 = method(first, 72, None, U64, U64, U32, U32)
        first_address = guest.address + guest.OFFSETS[0]
        second_address = guest.address + guest.OFFSETS[1]
        self.assert_diagnostic(write32, first, first_address + 1, 0, 0, 0)
        self.assert_diagnostic(write64, first, first_address + 4, 0, 0, 0)
        self.assert_diagnostic(write32, first, first_address, 0, 0, 1)

        payload = b"queue"
        upload = self.buffer(16, 2, 0xAC3)
        download = self.buffer(16, 3, 0x400)
        self.write_upload(upload, 0, payload)
        method(first, 15, None, PTR, U64, PTR, U64, U64)(
            first, download, 0, upload, 0, len(payload))
        if not remap:
            write64(first, first_address, 0x12345678DEADBEEF, 0, 0)
            write32(second, first_address + 4, 0xFEED0123, 0, 0)
        write32(second, second_address, 0xAABBCCDD, 0, 0)
        for commands in (first, second):
            self.assertEqual(method(commands, 9, HR)(commands), 0)
        self.assert_diagnostic(write32, second, first_address, 0, 0, 0)

        gate, done = (self.create_object(36, FENCE, (U64, U32), 0, 0) for _ in range(2))
        event, wait_event = self.completion_event()
        self.assertEqual(method(queue, 17, HR, PTR, U64)(queue, gate, 1), 0)
        try:
            method(queue, 10, None, U32, PTR)(queue, 2, (PTR * 2)(first, second))
            self.signal(queue, done, 1)
            self.assertEqual(method(done, 9, HR, U64, PTR)(done, 1, event), 0)
            self.assertEqual(wait_event(event, 15), 258)
            guest.assert_unchanged()
            if remap:
                guest.replace_and_restore()
        finally:
            self.assertEqual(method(gate, 10, HR, U64)(gate, 1), 0)
        self.assertEqual(wait_event(event, 10000), 0)
        self.assertEqual(self.read(download, len(payload)), payload)
        if remap:
            self.assertEqual(method(done, 8, U64)(done), (1 << 64) - 1)
            guest.assert_unchanged()
            return

        self.assertEqual(method(done, 8, U64)(done), 1)
        expected = bytearray(guest.expected)
        struct.pack_into("<Q", expected, guest.GUARD + guest.OFFSETS[0], 0xFEED0123DEADBEEF)
        struct.pack_into("<I", expected, guest.GUARD + guest.OFFSETS[1], 0xAABBCCDD)
        self.assertEqual(guest.contents(), expected)

        self.reset_commands(allocator, first)
        c.memset(first_address, 0xBC, 8)
        struct.pack_into("<Q", expected, guest.GUARD + guest.OFFSETS[0], 0xBCBCBCBCBCBCBCBC)
        self.assertEqual(method(first, 9, HR)(first), 0)
        method(queue, 10, None, U32, PTR)(queue, 1, (PTR * 1)(first))
        self.signal(queue, done, 2)
        self.assertEqual(method(done, 9, HR, U64, PTR)(done, 2, event), 0)
        self.assertEqual(wait_event(event, 10000), 0)
        self.assertEqual(guest.contents(), expected)

    def test_completion_value_writes_follow_the_gpu_and_recording_order(self):
        self.exercise_completion_values(remap=False)

    def test_completion_value_write_rejects_a_stale_mapping(self):
        self.exercise_completion_values(remap=True)

    def test_completion_values_reach_registered_private_graphics_memory(self):
        self.exercise_completion_values(remap=False, private=True)

    def await_value(self, cell, expected):
        deadline = time.monotonic() + 5
        while cell.value != expected and time.monotonic() < deadline:
            time.sleep(0.001)
        self.assertEqual(cell.value, expected)

    def test_wait64_suspends_only_its_suffix_and_preserves_queue_order(self):
        guest = GuestMemory(self, private=True)
        gate, prefix, suffix, later = (U64.from_address(guest.address + i * 8) for i in range(4))
        queue, allocator, first = self.queue_and_list(DIRECT)
        producer_queue, _, producer = self.queue_and_list(COMPUTE)
        observer_queue, _, _ = self.queue_and_list(DIRECT)
        _, _, second = self.queue_and_list(DIRECT, queue=queue)
        write = method(first, 72, None, U64, U64, U32, U32)
        wait64 = method(first, 74, None, U64, U32, U64, U32)

        upload = self.buffer(16, 2, 0xAC3)
        download = self.buffer(16, 3, 0x400)
        payload = b"prefix"
        self.write_upload(upload, 0, payload)
        method(first, 15, None, PTR, U64, PTR, U64, U64)(
            first, download, 0, upload, 0, len(payload))
        write(first, c.addressof(prefix), 1, 0, 0)
        wait64(first, c.addressof(gate), 7, 1, 1)
        write(first, c.addressof(suffix), 2, 0, 0)
        write(second, c.addressof(later), 3, 0, 0)
        write(producer, c.addressof(gate), 1, 0, 0)
        for commands in (first, second, producer):
            self.assertEqual(method(commands, 9, HR)(commands), 0)

        fence, observed = (self.create_object(36, FENCE, (U64, U32), 0, 0) for _ in range(2))
        event, wait_event = self.completion_event()
        method(queue, 10, None, U32, PTR)(queue, 1, (PTR * 1)(first))
        method(queue, 10, None, U32, PTR)(queue, 1, (PTR * 1)(second))
        self.signal(queue, fence, 1)
        self.assertEqual(method(observer_queue, 17, HR, PTR, U64)(observer_queue, fence, 1), 0)
        self.signal(observer_queue, observed, 1)
        self.assertEqual(method(observed, 9, HR, U64, PTR)(observed, 1, event), 0)
        self.await_value(prefix, 1)
        self.assertEqual(self.read(download, len(payload)), payload)
        self.assertEqual(wait_event(event, 30), 258)
        self.assertEqual((gate.value, suffix.value, later.value), (0, 0, 0))
        self.assertNotEqual(method(allocator, 8, HR)(allocator), 0)
        self.assertNotEqual(method(first, 10, HR, PTR, PTR)(first, allocator, None), 0)
        self.drop(first)
        self.drop(second)
        method(producer_queue, 10, None, U32, PTR)(producer_queue, 1, (PTR * 1)(producer))
        self.assertEqual(wait_event(event, 10000), 0)
        self.assertEqual(method(observed, 8, U64)(observed), 1)
        self.assertEqual((gate.value, prefix.value, suffix.value, later.value), (1, 1, 2, 3))
        self.assertEqual(method(allocator, 8, HR)(allocator), 0)

    def test_wait32_uses_mask_and_reads_cpu_updates_after_the_prefix(self):
        guest = GuestMemory(self, private=True)
        gate, prefix, suffix = (U32.from_address(guest.address + i * 4) for i in range(3))
        queue, allocator, first = self.queue_and_list(DIRECT)
        write = method(first, 71, None, U64, U32, U32, U32)
        wait32 = method(first, 73, None, U64, U32, U32, U32, U32)
        gate.value = 0xFFF0
        write(first, c.addressof(prefix), 1, 0, 0)
        wait32(first, c.addressof(gate), 3, 7, 0x0F, 0)
        write(first, c.addressof(suffix), 2, 0, 0)
        self.assertEqual(method(first, 9, HR)(first), 0)
        fence = self.create_object(36, FENCE, (U64, U32), 0, 0)
        event, wait_event = self.completion_event()
        method(queue, 10, None, U32, PTR)(queue, 1, (PTR * 1)(first))
        self.signal(queue, fence, 1)
        self.assertEqual(method(fence, 9, HR, U64, PTR)(fence, 1, event), 0)
        self.await_value(prefix, 1)
        gate.value = 0x1008
        self.assertEqual(wait_event(event, 30), 258)
        self.assertEqual(suffix.value, 0)
        gate.value = 0x1007
        self.assertEqual(wait_event(event, 10000), 0)
        self.assertEqual(method(fence, 8, U64)(fence), 1)
        self.assertEqual(suffix.value, 2)
        self.reset_commands(allocator, first)
        write(first, c.addressof(prefix), 3, 0, 0)
        self.assertEqual(method(first, 9, HR)(first), 0)
        method(queue, 10, None, U32, PTR)(queue, 1, (PTR * 1)(first))
        self.signal(queue, fence, 2)
        self.assertEqual(method(fence, 9, HR, U64, PTR)(fence, 2, event), 0)
        self.assertEqual(wait_event(event, 10000), 0)
        self.assertEqual((gate.value, prefix.value, suffix.value), (0x1007, 3, 2))

    def test_value_wait_rejects_replaced_memory_instead_of_running_its_suffix(self):
        guest = GuestMemory(self)
        gate = U64.from_address(guest.address + guest.OFFSETS[1])
        prefix, suffix = (U64.from_address(guest.address + i * 8) for i in range(2))
        queue, _, first = self.queue_and_list(DIRECT)
        write = method(first, 72, None, U64, U64, U32, U32)
        wait64 = method(first, 74, None, U64, U32, U64, U32)
        gate.value = 0
        prefix.value = 0
        suffix.value = 0
        write(first, c.addressof(prefix), 1, 0, 0)
        wait64(first, c.addressof(gate), 7, 1, 1)
        write(first, c.addressof(suffix), 2, 0, 0)
        self.assertEqual(method(first, 9, HR)(first), 0)
        done = self.create_object(36, FENCE, (U64, U32), 0, 0)
        event, wait_event = self.completion_event()
        method(queue, 10, None, U32, PTR)(queue, 1, (PTR * 1)(first))
        self.signal(queue, done, 1)
        self.assertEqual(method(done, 9, HR, U64, PTR)(done, 1, event), 0)
        self.await_value(prefix, 1)
        guest.expected = guest.contents()
        guest.replace_and_restore()
        gate.value = 1
        self.assertEqual(wait_event(event, 10000), 0)
        self.assertEqual(method(done, 8, U64)(done), (1 << 64) - 1)
        self.assertEqual(suffix.value, 0)

    def test_completion_timestamps_use_the_native_gpu_clock(self):
        guest = GuestMemory(self, private=True)
        c.memset(guest.address - guest.GUARD, 0xA7, guest.COVERAGE + 2 * guest.GUARD)
        guest.expected = guest.contents()
        queue, _, commands = self.queue_and_list(DIRECT)
        queries = self.create_object(39, "0d9658ae-ed45-469e-a61d-970ec583cab4",
                                     (PTR,), (U32 * 3)(1, 2, 0))
        brackets = self.buffer(16, 3, 0x400)
        upload = self.buffer(4 * 1024 * 1024, 2, 0xAC3)
        download = self.buffer(8 * 1024 * 1024, 3, 0x400)
        end_query = method(commands, 29, None, PTR, U32, U32)
        copy = method(commands, 15, None, PTR, U64, PTR, U64, U64)
        timestamp = method(commands, 72, None, U64, U64, U32, U32)
        end_query(commands, queries, 2, 0)
        copy(commands, download, 0, upload, 0, 4 * 1024 * 1024)
        for index in range(65):
            timestamp(commands, guest.address + index * 8, 0, 0, 1)
        copy(commands, download, 4 * 1024 * 1024, upload, 0, 4 * 1024 * 1024)
        end_query(commands, queries, 2, 1)
        method(commands, 30, None, PTR, U32, U32, U32, PTR, U64)(
            commands, queries, 2, 0, 2, brackets, 0)
        self.assertEqual(method(commands, 9, HR)(commands), 0)

        gate, done = (self.create_object(36, FENCE, (U64, U32), 0, 0) for _ in range(2))
        event, wait_event = self.completion_event()
        self.assertEqual(method(queue, 17, HR, PTR, U64)(queue, gate, 1), 0)
        try:
            method(queue, 10, None, U32, PTR)(queue, 1, (PTR * 1)(commands))
            self.signal(queue, done, 1)
            self.assertEqual(method(done, 9, HR, U64, PTR)(done, 1, event), 0)
            self.assertEqual(wait_event(event, 15), 258)
            guest.assert_unchanged()
        finally:
            self.assertEqual(method(gate, 10, HR, U64)(gate, 1), 0)
        self.assertEqual(wait_event(event, 10000), 0)
        self.assertEqual(method(done, 8, U64)(done), 1)

        before, after = struct.unpack("<QQ", self.read(brackets, 16))
        samples = struct.unpack("<65Q", c.string_at(guest.address, 65 * 8))
        self.assertGreater(before, 0)
        self.assertLess(before, after)
        self.assertEqual(samples, tuple(sorted(samples)))
        self.assertGreaterEqual(samples[0], before)
        self.assertLessEqual(samples[-1], after)
        contents = guest.contents()
        self.assertEqual(contents[:guest.GUARD], guest.expected[:guest.GUARD])
        self.assertEqual(contents[guest.GUARD + 65 * 8:], guest.expected[guest.GUARD + 65 * 8:])

    def exercise_address(self, separate_queues, invalidate=False, *, private=False):
        guest = GuestMemory(self, private=private)
        c.memset(guest.address - guest.GUARD, 0xA7, guest.COVERAGE + 2 * guest.GUARD)
        desc = views.AddressBufferDesc(1, 0, guest.COVERAGE, 1, 1, 1, 0, 1, 0, 1, 0x20004)
        output = self.create_object(133, views.RESOURCE, (views.ADDRESS, PTR, c.c_int32, PTR),
                                    guest.address, c.byref(desc), -1, None)
        root = self.root_signature()
        shader = views.compile_shader(SHADER.replace(b"results[offset + id.x] = value;",
                                                    b"results[offset + id.x] ^= value;"))
        pipeline_desc = views.ComputeDesc(root, c.addressof(shader), len(shader) - 1)
        pipeline = self.create_object(11, views.PIPELINE, (PTR,), c.byref(pipeline_desc))
        constants = self.buffer(256, 2, 0xAC3)
        seeds_buffer = self.buffer(HALF_BYTES, 2, 0xAC3)
        seeds = [(0x632BE59B ^ (index * 0x5BD1E995)) & MASK for index in range(LANES)]
        self.write_upload(seeds_buffer, 0, struct.pack(f"<{LANES}I", *seeds))

        heap = self.heap(4, True)
        scratch = (U64 * 16)()
        start = c.addressof(scratch)
        table = method(heap, 10, views.ADDRESS)(heap)
        gpu_address = method(constants, 11, U64)(constants)
        cbv = (U32 * 4)(gpu_address & MASK, gpu_address >> 32, 256, 0)
        srv = (U32 * 10)(views.R32_UINT, views.BUFFER, views.DEFAULT_COMPONENT_MAPPING, 0, 0, 0, LANES)
        method(self.device, 17, None, PTR, views.ADDRESS)(self.device, c.byref(cbv), start)
        create_srv = method(self.device, 18, None, PTR, PTR, views.ADDRESS)
        create_srv(self.device, seeds_buffer, c.byref(srv), start + views.STRIDE)
        create_srv(self.device, None, c.byref(srv), start + 2 * views.STRIDE)
        create_uav = method(self.device, 19, None, PTR, PTR, PTR, views.ADDRESS)
        copy_descriptors = method(self.device, 24, None, U32, views.ADDRESS, views.ADDRESS, U32)

        producer_queue, producer_allocator, producer = self.queue_and_list(COMPUTE if separate_queues else DIRECT)
        consumer_queue = producer_queue
        if separate_queues:
            consumer_queue, consumer_allocator, consumer = self.queue_and_list(COPY)
            consumer_download = self.buffer(12, 3, 0x400)
        gate = self.create_object(36, FENCE, (U64, U32), 0, 0)
        written = self.create_object(36, FENCE, (U64, U32), 0, 0)
        finished = self.create_object(36, FENCE, (U64, U32), 0, 0)
        kernel = c.WinDLL("kernel32", use_last_error=True)
        event = bind(kernel, "CreateEventW", PTR, PTR, c.c_int, c.c_int, c.c_wchar_p)(None, 0, 0, None)
        self.assertTrue(event, c.get_last_error())
        self.addCleanup(bind(kernel, "CloseHandle", c.c_int, PTR), event)
        wait_event = bind(kernel, "WaitForSingleObject", U32, PTR, U32)

        for turn in range(1, 7):
            if turn > 1:
                self.reset_commands(producer_allocator, producer)
                if separate_queues:
                    self.reset_commands(consumer_allocator, consumer)
            offset = guest.OFFSETS[(turn - 1) & 1]
            iterations = 7000 + turn * 103
            salt = (0x94D049BB * turn) & MASK
            params = struct.pack("<III", iterations, salt, 0)
            self.write_upload(constants, 0, params)
            prior = [(turn * 31 + index * 257) & MASK for index in range(LANES)]
            c.memmove(guest.address + offset, struct.pack(f"<{LANES}I", *prior), HALF_BYTES)
            c.memset(guest.address + offset + HALF_BYTES, 0xC4, 64)
            guest.expected = guest.contents()
            values = struct.unpack(f"<{LANES}I", reference_values(seeds, iterations, salt))
            result = struct.pack(f"<{LANES}I", *(value ^ old for value, old in zip(values, prior)))
            expected = bytearray(guest.expected)
            expected[guest.GUARD + offset:guest.GUARD + offset + HALF_BYTES] = result

            uav = (U32 * 10)(views.R32_UINT, views.BUFFER, offset // 4, 0, LANES + 16)
            create_uav(self.device, output, None, c.byref(uav), start + 3 * views.STRIDE)
            copy_descriptors(self.device, 4, table, start, 0)
            method(producer, 25, None, PTR)(producer, pipeline)
            method(producer, 32, None, U32, PTR)(producer, 1, (PTR * 1)(heap))
            method(producer, 33, None, PTR)(producer, root)
            method(producer, 35, None, U32, views.ADDRESS)(producer, 0, table)
            method(producer, 14, None, U32, U32, U32)(producer, 1, 1, 1)
            self.assertEqual(method(producer, 9, HR)(producer), 0)
            if separate_queues:
                method(consumer, 15, None, PTR, U64, PTR, U64, U64)(consumer, consumer_download, 0, constants, 0, 12)
                self.assertEqual(method(consumer, 9, HR)(consumer), 0)

            self.assertEqual(method(producer_queue, 17, HR, PTR, U64)(producer_queue, gate, turn), 0)
            stale = invalidate and turn == 6
            try:
                method(producer_queue, 10, None, U32, PTR)(producer_queue, 1, (PTR * 1)(producer))
                if separate_queues:
                    self.signal(producer_queue, written, turn)
                    self.assertEqual(method(consumer_queue, 17, HR, PTR, U64)(consumer_queue, written, turn), 0)
                    method(consumer_queue, 10, None, U32, PTR)(consumer_queue, 1, (PTR * 1)(consumer))
                self.signal(consumer_queue, finished, turn)
                self.assertEqual(method(finished, 9, HR, U64, PTR)(finished, turn, event), 0)
                self.assertEqual(wait_event(event, 10), 258)
                guest.assert_unchanged()
                if stale:
                    guest.replace_and_restore()
            finally:
                self.assertEqual(method(gate, 10, HR, U64)(gate, turn), 0)
            self.assertEqual(wait_event(event, 10000), 0)
            if stale:
                self.assertEqual(method(finished, 8, U64)(finished), (1 << 64) - 1)
                guest.assert_unchanged()
                return
            self.assertEqual(method(finished, 8, U64)(finished), turn)
            self.assertEqual(guest.contents(), expected, f"automatic publication mismatch, turn {turn}")
            self.assertEqual(self.read(output, guest.COVERAGE), expected[guest.GUARD:-guest.GUARD])
            if separate_queues:
                self.assertEqual(self.read(consumer_download, 12), params)

    def test_address_uav_automatically_publishes_to_guest_memory(self):
        self.exercise_address(False)

    def test_address_uav_publishes_to_registered_private_graphics_memory(self):
        self.exercise_address(False, private=True)

    def test_address_uav_cross_queue_publication_detects_stale_mapping(self):
        self.exercise_address(True, invalidate=True)

    def address_output(self):
        guest = GuestMemory(self)
        c.memset(guest.address - guest.GUARD, 0xA7, guest.COVERAGE + 2 * guest.GUARD)
        desc = views.AddressBufferDesc(1, 0, guest.COVERAGE, 1, 1, 1, 0, 1, 0, 1, 0x20004)
        output = self.create_object(133, views.RESOURCE, (views.ADDRESS, PTR, c.c_int32, PTR),
                                    guest.address, c.byref(desc), -1, None)
        return guest, output

    def pipeline_for(self, root, source):
        shader = views.compile_shader(source)
        desc = views.ComputeDesc(root, c.addressof(shader), len(shader) - 1)
        return self.create_object(11, views.PIPELINE, (PTR,), c.byref(desc))

    def record_address_dispatch(self, commands, root, pipeline, source, source_first, output, output_first,
                                iterations, salt, *, placed_source=None, byte_view=False):
        constants = self.buffer(256, 2, 0xAC3)
        self.write_upload(constants, 0, struct.pack("<III", iterations, salt, 0))
        heap = self.heap(4, True)
        scratch = (U64 * 16)()
        start = c.addressof(scratch)
        table = method(heap, 10, views.ADDRESS)(heap)
        address = method(constants, 11, U64)(constants)
        cbv = (U32 * 4)(address & MASK, address >> 32, 256, 0)
        srv = (U32 * 10)(views.R32_UINT, views.BUFFER, views.DEFAULT_COMPONENT_MAPPING, 0,
                         source_first, 0, LANES)
        uav = (U32 * 10)(views.R32_UINT, views.BUFFER, output_first, 0, LANES)
        method(self.device, 17, None, PTR, views.ADDRESS)(self.device, c.byref(cbv), start)
        create_srv = method(self.device, 18, None, PTR, PTR, views.ADDRESS)
        if placed_source is None:
            create_srv(self.device, source, c.byref(srv), start + views.STRIDE)
        else:
            self.place_buffer_srv(placed_source, source_first, start + views.STRIDE, byte_view=byte_view)
        null_view = (U32 * 10)(views.R32_UINT, views.BUFFER, views.DEFAULT_COMPONENT_MAPPING, 0, 0, 0, LANES)
        create_srv(self.device, None, c.byref(null_view), start + 2 * views.STRIDE)
        method(self.device, 19, None, PTR, PTR, PTR, views.ADDRESS)(
            self.device, output, None, c.byref(uav), start + 3 * views.STRIDE)
        method(self.device, 24, None, U32, views.ADDRESS, views.ADDRESS, U32)(self.device, 4, table, start, 0)
        method(commands, 25, None, PTR)(commands, pipeline)
        method(commands, 32, None, U32, PTR)(commands, 1, (PTR * 1)(heap))
        method(commands, 33, None, PTR)(commands, root)
        method(commands, 35, None, U32, views.ADDRESS)(commands, 0, table)
        method(commands, 14, None, U32, U32, U32)(commands, 1, 1, 1)

    def place_buffer_srv(self, guest, first, handle, *, byte_view):
        create = method(self.device, 70, None, PTR, PTR, views.ADDRESS)
        resource = views.AddressBufferDesc(1, 0, guest.COVERAGE, 1, 1, 1, 0, 1, 0, 1, 0x20004)
        format_value, flags, size = (62, 0, 1) if byte_view else (39, 1, 4)
        desc = (U32 * 16)(format_value, views.BUFFER, views.DEFAULT_COMPONENT_MAPPING, 0, first, 0,
                          LANES, 0, flags, 0, guest.address & MASK, guest.address >> 32)
        create(self.device, c.byref(resource), c.byref(desc), handle)
        before = c.string_at(handle, views.STRIDE)
        desc[4] = guest.COVERAGE // size - 1
        self.assert_diagnostic(create, self.device, c.byref(resource), c.byref(desc), handle)
        self.assertEqual(c.string_at(handle, views.STRIDE), before)

    def completion_event(self):
        kernel = c.WinDLL("kernel32", use_last_error=True)
        event = bind(kernel, "CreateEventW", PTR, PTR, c.c_int, c.c_int, c.c_wchar_p)(None, 0, 0, None)
        self.assertTrue(event, c.get_last_error())
        self.addCleanup(bind(kernel, "CloseHandle", c.c_int, PTR), event)
        return event, bind(kernel, "WaitForSingleObject", U32, PTR, U32)

    def exercise_pending_batches(self, separate_queues, invalidate=False):
        guest, output = self.address_output()
        offset = guest.OFFSETS[0]
        prior = [(index * 129 + 7) & MASK for index in range(LANES)]
        seeds = [(0x632BE59B ^ (index * 0x5BD1E995)) & MASK for index in range(LANES)]
        c.memmove(guest.address + offset, struct.pack(f"<{LANES}I", *prior), HALF_BYTES)
        guest.expected = guest.contents()
        seeds_buffer = self.buffer(HALF_BYTES, 2, 0xAC3)
        self.write_upload(seeds_buffer, 0, struct.pack(f"<{LANES}I", *seeds))
        root = self.root_signature()
        pipeline = self.pipeline_for(root, SHADER.replace(b"results[offset + id.x] = value;",
                                                          b"results[offset + id.x] ^= value;"))
        if separate_queues:
            consumer_queue, _, second = self.queue_and_list(COMPUTE)
            queue, _, first = self.queue_and_list(COMPUTE)
        else:
            queue, _, first = self.queue_and_list(DIRECT)
            consumer_queue, _, second = self.queue_and_list(DIRECT, queue)
        params = [(7011, 0xB34C8F12), (8101, 0x91E4A2C7)]
        expected_lanes = prior
        for commands, (iterations, salt) in zip((first, second), params):
            self.record_address_dispatch(commands, root, pipeline, seeds_buffer, 0, output, offset // 4, iterations, salt)
            self.assertEqual(method(commands, 9, HR)(commands), 0)
            values = struct.unpack(f"<{LANES}I", reference_values(seeds, iterations, salt))
            expected_lanes = [value ^ old for value, old in zip(values, expected_lanes)]
        gate = self.create_object(36, FENCE, (U64, U32), 0, 0)
        written = self.create_object(36, FENCE, (U64, U32), 0, 0)
        finished = self.create_object(36, FENCE, (U64, U32), 0, 0)
        event, wait_event = self.completion_event()
        self.assertEqual(method(queue, 17, HR, PTR, U64)(queue, gate, 1), 0)
        try:
            method(queue, 10, None, U32, PTR)(queue, 1, (PTR * 1)(first))
            if separate_queues:
                self.signal(queue, written, 1)
                self.assertEqual(method(consumer_queue, 17, HR, PTR, U64)(consumer_queue, written, 1), 0)
            execute = method(consumer_queue, 10, None, U32, PTR)
            if invalidate:
                guest.replace_and_restore()
                self.assert_diagnostic(execute, consumer_queue, 1, (PTR * 1)(second))
            else:
                execute(consumer_queue, 1, (PTR * 1)(second))
            self.signal(consumer_queue, finished, 1)
            self.assertEqual(method(finished, 9, HR, U64, PTR)(finished, 1, event), 0)
            self.assertEqual(wait_event(event, 10), 258)
            guest.assert_unchanged()
        finally:
            self.assertEqual(method(gate, 10, HR, U64)(gate, 1), 0)
        self.assertEqual(wait_event(event, 10000), 0)
        if invalidate:
            self.assertEqual(method(finished, 8, U64)(finished), (1 << 64) - 1)
            guest.assert_unchanged()
            return
        self.assertEqual(method(finished, 8, U64)(finished), 1)
        expected = bytearray(guest.expected)
        expected[guest.GUARD + offset:guest.GUARD + offset + HALF_BYTES] = struct.pack(f"<{LANES}I", *expected_lanes)
        self.assertEqual(guest.contents(), expected)

    def test_address_uav_uses_pending_gpu_bytes_for_the_next_batch(self):
        self.exercise_pending_batches(False)

    def test_address_uav_publication_order_across_queues(self):
        self.exercise_pending_batches(True)

    def test_address_uav_rejects_reuse_of_an_invalidated_pending_mapping(self):
        self.exercise_pending_batches(False, invalidate=True)

    def test_address_uav_is_read_by_a_shader_on_another_queue(self):
        self.exercise_cross_queue_shader_read(placed=False)

    def test_placed_buffer_srv_reads_pending_gpu_bytes_on_another_queue(self):
        self.exercise_cross_queue_shader_read(placed=True)

    def exercise_cross_queue_shader_read(self, placed):
        guest, output = self.address_output()
        offset = guest.OFFSETS[0]
        prior = [(index * 129 + 7) & MASK for index in range(LANES)]
        seeds = [(0x632BE59B ^ (index * 0x5BD1E995)) & MASK for index in range(LANES)]
        c.memmove(guest.address + offset, struct.pack(f"<{LANES}I", *prior), HALF_BYTES)
        guest.expected = guest.contents()
        seeds_buffer = self.buffer(HALF_BYTES, 2, 0xAC3)
        self.write_upload(seeds_buffer, 0, struct.pack(f"<{LANES}I", *seeds))
        consumer_output = self.buffer(HALF_BYTES, 1, COMMON, flags=4)
        download = self.buffer(HALF_BYTES, 3, 0x400)
        root = self.root_signature()
        producer_pipeline = self.pipeline_for(root, SHADER.replace(b"results[offset + id.x] = value;",
                                                                   b"results[offset + id.x] ^= value;"))
        consumer_pipeline = self.pipeline_for(root, RAW_SOURCE_SHADER if placed else SHADER)
        producer_queue, _, producer = self.queue_and_list(COMPUTE)
        consumer_queue, _, consumer = self.queue_and_list(COMPUTE)
        producer_iterations, producer_salt = 7011, 0xB34C8F12
        consumer_iterations, consumer_salt = 1301, 0x91E4A2C7
        self.record_address_dispatch(producer, root, producer_pipeline, seeds_buffer, 0, output,
                                     offset // 4, producer_iterations, producer_salt)
        self.assertEqual(method(producer, 9, HR)(producer), 0)
        self.transition(consumer, consumer_output, COMMON, UNORDERED_ACCESS)
        self.record_address_dispatch(consumer, root, consumer_pipeline, output, offset // 4, consumer_output,
                                     0, consumer_iterations, consumer_salt, placed_source=guest if placed else None)
        self.transition(consumer, consumer_output, UNORDERED_ACCESS, COPY_SOURCE)
        method(consumer, 15, None, PTR, U64, PTR, U64, U64)(consumer, download, 0, consumer_output, 0, HALF_BYTES)
        self.assertEqual(method(consumer, 9, HR)(consumer), 0)

        gate = self.create_object(36, FENCE, (U64, U32), 0, 0)
        written = self.create_object(36, FENCE, (U64, U32), 0, 0)
        finished = self.create_object(36, FENCE, (U64, U32), 0, 0)
        event, wait_event = self.completion_event()
        self.assertEqual(method(producer_queue, 17, HR, PTR, U64)(producer_queue, gate, 1), 0)
        try:
            method(producer_queue, 10, None, U32, PTR)(producer_queue, 1, (PTR * 1)(producer))
            self.signal(producer_queue, written, 1)
            self.assertEqual(method(consumer_queue, 17, HR, PTR, U64)(consumer_queue, written, 1), 0)
            method(consumer_queue, 10, None, U32, PTR)(consumer_queue, 1, (PTR * 1)(consumer))
            self.signal(consumer_queue, finished, 1)
            self.assertEqual(method(finished, 9, HR, U64, PTR)(finished, 1, event), 0)
            self.assertEqual(wait_event(event, 10), 258)
            guest.assert_unchanged()
        finally:
            self.assertEqual(method(gate, 10, HR, U64)(gate, 1), 0)
        self.assertEqual(wait_event(event, 10000), 0)
        self.assertEqual(method(finished, 8, U64)(finished), 1)
        values = struct.unpack(f"<{LANES}I", reference_values(seeds, producer_iterations, producer_salt))
        result_lanes = [value ^ old for value, old in zip(values, prior)]
        expected = bytearray(guest.expected)
        expected[guest.GUARD + offset:guest.GUARD + offset + HALF_BYTES] = struct.pack(f"<{LANES}I", *result_lanes)
        self.assertEqual(guest.contents(), expected)
        self.assertEqual(self.read(download, HALF_BYTES), reference_values(result_lanes, consumer_iterations, consumer_salt))

    def test_placed_buffer_srv_reads_current_mapped_pages_without_a_resource_object(self):
        for byte_view in (False, True):
            with self.subTest(byte_view=byte_view):
                self.exercise_placed_mapped_srv(byte_view)

    def exercise_placed_mapped_srv(self, byte_view):
        guest = GuestMemory(self)
        offset = guest.OFFSETS[0] + int(byte_view)
        size = 1 if byte_view else 4
        c.memset(guest.address - guest.GUARD, 0xB6, guest.COVERAGE + 2 * guest.GUARD)
        queue, _, commands = self.queue_and_list(DIRECT)
        root = self.root_signature()
        pipeline = self.pipeline_for(root, SHADER if byte_view else RAW_SOURCE_SHADER)
        output = self.buffer(HALF_BYTES, 1, COMMON, flags=4)
        download = self.buffer(HALF_BYTES, 3, 0x400)
        iterations, salt = 9, 0x83B410AE
        self.transition(commands, output, COMMON, UNORDERED_ACCESS)
        self.record_address_dispatch(commands, root, pipeline, None, offset // size, output, 0,
                                     iterations, salt, placed_source=guest, byte_view=byte_view)
        self.transition(commands, output, UNORDERED_ACCESS, COPY_SOURCE)
        method(commands, 15, None, PTR, U64, PTR, U64, U64)(commands, download, 0, output, 0, HALF_BYTES)
        self.assertEqual(method(commands, 9, HR)(commands), 0)
        guest.expected = guest.contents()
        guest.replace_and_restore()
        mask, code = (0xFF, "B") if byte_view else (MASK, "I")
        seeds = [(0xD43FA02C ^ (index * 0x97531)) & mask for index in range(LANES)]
        c.memmove(guest.address + offset, struct.pack(f"<{LANES}{code}", *seeds), size * LANES)
        guest.expected = guest.contents()
        method(queue, 10, None, U32, PTR)(queue, 1, (PTR * 1)(commands))
        finished = self.create_object(36, FENCE, (U64, U32), 0, 0)
        self.signal(queue, finished, 1)
        event, wait_event = self.completion_event()
        self.assertEqual(method(finished, 9, HR, U64, PTR)(finished, 1, event), 0)
        self.assertEqual(wait_event(event, 10000), 0)
        self.assertEqual(method(finished, 8, U64)(finished), 1)
        self.assertEqual(self.read(download, HALF_BYTES), reference_values(seeds, iterations, salt))
        guest.assert_unchanged()


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("directory", type=Path)
    DIRECTORY = parser.parse_args().directory.resolve(strict=True)
    suite = unittest.TestSuite([
        GpuReadback("test_shader_write_and_readback_in_one_queue"),
        GpuReadback("test_shader_write_and_readback_across_compute_and_copy_queues"),
        GpuReadback("test_guest_publication_from_completed_direct_queue_readback"),
        GpuReadback("test_guest_publication_from_completed_cross_queue_readback"),
        GpuReadback("test_completion_value_writes_follow_the_gpu_and_recording_order"),
        GpuReadback("test_completion_value_write_rejects_a_stale_mapping"),
        GpuReadback("test_completion_values_reach_registered_private_graphics_memory"),
        GpuReadback("test_wait64_suspends_only_its_suffix_and_preserves_queue_order"),
        GpuReadback("test_wait32_uses_mask_and_reads_cpu_updates_after_the_prefix"),
        GpuReadback("test_value_wait_rejects_replaced_memory_instead_of_running_its_suffix"),
        GpuReadback("test_completion_timestamps_use_the_native_gpu_clock"),
        GpuReadback("test_address_uav_automatically_publishes_to_guest_memory"),
        GpuReadback("test_address_uav_publishes_to_registered_private_graphics_memory"),
        GpuReadback("test_address_uav_cross_queue_publication_detects_stale_mapping"),
        GpuReadback("test_address_uav_uses_pending_gpu_bytes_for_the_next_batch"),
        GpuReadback("test_address_uav_publication_order_across_queues"),
        GpuReadback("test_address_uav_rejects_reuse_of_an_invalidated_pending_mapping"),
        GpuReadback("test_address_uav_is_read_by_a_shader_on_another_queue"),
        GpuReadback("test_placed_buffer_srv_reads_pending_gpu_bytes_on_another_queue"),
        GpuReadback("test_placed_buffer_srv_reads_current_mapped_pages_without_a_resource_object"),
    ])
    result = unittest.TextTestRunner(verbosity=2).run(suite)
    raise SystemExit(0 if result.wasSuccessful() else 1)
