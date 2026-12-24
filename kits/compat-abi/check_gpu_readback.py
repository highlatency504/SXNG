import argparse
import ctypes as c
from pathlib import Path
import struct
import unittest
from unittest.mock import patch

import check_views as views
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

    def exercise(self, separate_queues):
        root = self.root_signature()
        with patch.object(views, "SHADER", SHADER):
            shader = views.compile_shader()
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
            finally:
                self.assertEqual(method(gate, 10, HR, U64)(gate, turn), 0)
            self.assertEqual(wait_event(event, 10000), 0, f"GPU fence did not complete, turn {turn}")
            self.assertEqual(method(finished, 8, U64)(finished), turn)
            self.assertEqual(self.read(download, length), b"".join(block for block in previous if block is not None),
                             f"GPU readback data mismatch, turn {turn}")
            self.assertEqual(method(self.device, 37, HR)(self.device), 0)

    def test_shader_write_and_readback_in_one_queue(self):
        self.exercise(False)

    def test_shader_write_and_readback_across_compute_and_copy_queues(self):
        self.exercise(True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("directory", type=Path)
    DIRECTORY = parser.parse_args().directory.resolve(strict=True)
    suite = unittest.TestSuite([
        GpuReadback("test_shader_write_and_readback_in_one_queue"),
        GpuReadback("test_shader_write_and_readback_across_compute_and_copy_queues"),
    ])
    result = unittest.TextTestRunner(verbosity=2).run(suite)
    raise SystemExit(0 if result.wasSuccessful() else 1)
