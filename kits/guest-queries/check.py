import argparse
import ctypes as c
from pathlib import Path
import struct
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "first-frame"))
import check as frame

views = frame.views
HR, PTR, U32, U64, method = frame.HR, frame.PTR, frame.U32, frame.U64, frame.method
QUERY_HEAP = "0d9658ae-ed45-469e-a61d-970ec583cab4"
INVALID_ARGUMENT = 0x80070057
UNSUPPORTED_SLOT = 0xE0535801


class QueryCheck(frame.FirstFrame):
    def make_heap(self, kind, count):
        return self.create_object(39, QUERY_HEAP, (PTR,), (U32 * 3)(kind, count, 1))

    def boundary(self, slot, heap, kind, index):
        method(self.commands, slot, None, PTR, U32, U32)(self.commands, heap, kind, index)

    def resolve(self, heap, kind, first, count, destination, offset=0):
        method(self.commands, 30, None, PTR, U32, U32, U32, PTR, U64)(
            self.commands, heap, kind, first, count, destination, offset,
        )

    def recorder(self):
        super().recorder()
        if self._measure_draw:
            self.samples = self.make_heap(0, 2460)
            self.query_output = self.buffer(16, 3, 0x400)
            self.boundary(28, self.samples, 0, 2459)

    def submit(self, value):
        if self._measure_draw:
            self.boundary(29, self.samples, 0, 2459)
            self.resolve(self.samples, 0, 2459, 1, self.query_output, 8)
            self.drop(self.samples)
        super().submit(value)

    def rows(self, readback, pitch=256):
        rows = super().rows(readback, pitch)
        if self._measure_draw:
            samples = struct.unpack_from("<Q", self.read(self.query_output, 16), 8)[0]
            red = bytes((255, 0, 0, 255))
            drawn = sum(
                row[offset:offset + 4] == red
                for row in rows
                for offset in range(0, len(row), len(red))
            )
            self.assertGreater(drawn, 0)
            self.assertEqual(samples, drawn)
        return rows

    def setUp(self):
        super().setUp()
        self._measure_draw = False

    def query_occlusion_matches_pixels_in_the_first_frame(self):
        self._measure_draw = True
        self.frame_f05_guest_graphics_pipeline_draws_a_triangle()

    def query_empty_occlusion_and_hardware_timestamps(self):
        self.recorder()
        occlusion = self.make_heap(0, 2)
        timestamps = self.make_heap(1, 2)
        destination = self.buffer(32, 3, 0x400)

        self.boundary(29, timestamps, 2, 0)
        self.boundary(28, occlusion, 0, 0)
        self.boundary(28, occlusion, 1, 1)
        self.boundary(29, occlusion, 1, 1)
        self.boundary(29, occlusion, 0, 0)
        self.boundary(29, timestamps, 2, 1)
        self.resolve(occlusion, 0, 0, 1, destination)
        self.resolve(occlusion, 1, 1, 1, destination, 8)
        self.resolve(timestamps, 2, 0, 2, destination, 16)
        self.drop(occlusion)
        self.drop(timestamps)
        self.submit(1)
        self.finish(1)
        samples, binary, start, end = struct.unpack("<4Q", self.read(destination, 32))
        self.assertEqual((samples, binary), (0, 0))
        self.assertGreater(start, 0)
        self.assertGreaterEqual(end, start)

    def query_invalid_descriptor_and_unfinished_recording(self):
        create = method(self.device, 39, HR, PTR, PTR, c.POINTER(PTR))
        for desc in ((0, 0, 1), (0, 1, 2)):
            out = PTR(1)
            self.assertEqual(create(self.device, (U32 * 3)(*desc), views.guid(QUERY_HEAP), c.byref(out))
                             & 0xFFFFFFFF, INVALID_ARGUMENT)
            self.assertIsNone(out.value)

        self.recorder()
        heap = self.make_heap(0, 1)
        destination = self.buffer(8, 3, 0x400)
        with self.assertRaises(OSError) as exception:
            self.resolve(heap, 0, 0, 1, destination)
        self.assertEqual(exception.exception.winerror & 0xFFFFFFFF, UNSUPPORTED_SLOT)

        self.boundary(28, heap, 0, 0)
        close = method(self.commands, 9, HR)
        self.assertEqual(close(self.commands) & 0xFFFFFFFF, INVALID_ARGUMENT)
        self.boundary(29, heap, 0, 0)
        self.resolve(heap, 0, 0, 1, destination)
        self.submit(1)
        self.finish(1)
        self.restart()
        with self.assertRaises(OSError) as exception:
            self.resolve(heap, 0, 0, 1, destination)
        self.assertEqual(exception.exception.winerror & 0xFFFFFFFF, UNSUPPORTED_SLOT)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("directory", type=Path)
    args = parser.parse_args()
    views.DIRECTORY = args.directory.resolve(strict=True)
    frame.REQUIRE_FRAME = True
    loader = unittest.TestLoader()
    loader.testMethodPrefix = "query_"
    result = unittest.TextTestRunner(verbosity=2).run(loader.loadTestsFromTestCase(QueryCheck))
    return 0 if result.wasSuccessful() else 1


if __name__ == "__main__":
    raise SystemExit(main())
