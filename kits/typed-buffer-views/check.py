import argparse
import ctypes as c
from pathlib import Path
import struct
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "compat-abi"))
import check_gpu_readback as fixture
from check_abi import PTR, U32, U64, bind
from check_device import method

views = fixture.views
FORMAT_R16_UINT = 57
COUNT = 3072

SHADER = b"""
Buffer<uint> input_data : register(t0);
RWBuffer<uint> output_data : register(u0);

[numthreads(64, 1, 1)]
void main(uint3 id : SV_DispatchThreadID)
{
    uint count;
    input_data.GetDimensions(count);
    if (id.x < count) {
        output_data[id.x] = input_data[id.x];
    }
}
"""


class MappedIndices(fixture.GuestMemory):
    COVERAGE = COUNT * 2


class CommittedIndices:
    COVERAGE = COUNT * 2

    def __init__(self, test):
        self.test = test
        allocate = bind(test.modules[0], "XMemVirtualAlloc", PTR, PTR, c.c_size_t, U32, U64, U32)
        self.address = allocate(None, self.COVERAGE, 0x3000, 3, 4)
        test.assertTrue(self.address)
        test.addCleanup(lambda: test.assertTrue(fixture.memory.WIN32.VirtualFree(self.address, 0, 0x8000)))
        self.expected = b""

    def contents(self):
        return c.string_at(self.address, self.COVERAGE)

    def assert_unchanged(self):
        self.test.assertEqual(self.contents(), self.expected)


class TypedBufferCheck(fixture.GpuReadback):
    def typed_reads_each_index_from_a_copy_of_the_placed_view(self):
        for memory_type in (MappedIndices, CommittedIndices):
            for first in (0, 1):
                with self.subTest(memory=memory_type.__name__, first=first):
                    self.read_indices(memory_type(self), first)

    def read_indices(self, guest, first):
        pattern = [((index * 23173) ^ 0xA65B) & 0xFFFF for index in range(COUNT)]
        prefix = struct.pack(f"<{COUNT}H", *pattern)
        c.memmove(guest.address, prefix, len(prefix))
        guest.expected = guest.contents()
        count = COUNT - first
        size = count * 4
        root = self.root_signature((((0, 1, 0), (1, 1, 0)),))
        pipeline = self.pipeline_for(root, SHADER)
        output = self.buffer(size, 1, 0, flags=4)
        readback = self.buffer(size, 3, 0x400)
        heap = self.heap(2, True)
        scratch = (fixture.U64 * 8)()
        start = c.addressof(scratch)
        table = method(heap, 10, views.ADDRESS)(heap)
        resource = views.AddressBufferDesc(1, 0, guest.COVERAGE, 1, 1, 1, 0, 1, 0, 1, 0x10000)
        desc = (U32 * 16)(FORMAT_R16_UINT, views.BUFFER, views.DEFAULT_COMPONENT_MAPPING, 0, first, 0,
                          count, 0, 0, 0, guest.address & 0xFFFFFFFF, guest.address >> 32)
        create = method(self.device, 70, None, PTR, PTR, views.ADDRESS)
        create(self.device, c.byref(resource), c.byref(desc), start)
        before = c.string_at(start, views.STRIDE)
        desc[6] += 1
        self.assert_diagnostic(create, self.device, c.byref(resource), c.byref(desc), start)
        self.assertEqual(c.string_at(start, views.STRIDE), before)
        uav = (U32 * 10)(views.R32_UINT, views.BUFFER, 0, 0, count)
        method(self.device, 19, None, PTR, PTR, PTR, views.ADDRESS)(
            self.device, output, None, c.byref(uav), start + views.STRIDE,
        )
        method(self.device, 24, None, U32, views.ADDRESS, views.ADDRESS, U32)(
            self.device, 2, table, start, 0,
        )

        self.recorder()
        commands = self.commands
        self.transition(commands, output, 0, fixture.UNORDERED_ACCESS)
        method(commands, 25, None, PTR)(commands, pipeline)
        method(commands, 32, None, U32, PTR)(commands, 1, (PTR * 1)(heap))
        method(commands, 33, None, PTR)(commands, root)
        method(commands, 35, None, U32, views.ADDRESS)(commands, 0, table)
        method(commands, 14, None, U32, U32, U32)(commands, (count + 63) // 64, 1, 1)
        self.transition(commands, output, fixture.UNORDERED_ACCESS, fixture.COPY_SOURCE)
        self.copy_buffer(readback, output, size)
        self.submit(1)
        self.finish(1)
        self.assertEqual(struct.unpack(f"<{count}I", self.read(readback, size)), tuple(pattern[first:]))
        guest.assert_unchanged()


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("directory", type=Path)
    args = parser.parse_args()
    fixture.DIRECTORY = args.directory.resolve(strict=True)
    loader = unittest.TestLoader()
    loader.testMethodPrefix = "typed_"
    result = unittest.TextTestRunner(verbosity=2).run(loader.loadTestsFromTestCase(TypedBufferCheck))
    return 0 if result.wasSuccessful() else 1


if __name__ == "__main__":
    raise SystemExit(main())
