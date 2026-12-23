import argparse
import ctypes as C
from concurrent.futures import ThreadPoolExecutor
import math
from pathlib import Path
import statistics
import threading
import time
import unittest


HRESULT = C.c_int32
U32 = C.c_uint32
HANDLE = C.c_void_p
FLOATS = C.POINTER(C.c_float)
OK = 0
INVALID_ARGUMENT = C.c_int32(0x80070057).value
INVALID_POINTER = C.c_int32(0x80004003).value
OUT_OF_MEMORY = C.c_int32(0x8007000E).value
NOT_IMPLEMENTED = C.c_int32(0x80004001).value
TRAILER_TAG = 0xFFFFACE1


class Description(C.Structure):
    _pack_ = 1
    _fields_ = [
        ("mode", U32), ("flags", U32), ("frames", U32),
        ("channels", U32), ("words", U32), ("response", FLOATS),
    ]


class Command(C.Structure):
    _fields_ = [
        ("gains", C.c_float * 2), ("input", FLOATS),
        ("output", FLOATS), ("reserved", C.c_uint64),
    ]


class Completion(C.Structure):
    _fields_ = [
        ("submitted", U32), ("completed", U32),
        ("reserved", U32), ("result", HRESULT),
    ]


class Dsp:
    def __init__(self, dll):
        library = C.WinDLL(str(Path(dll).resolve()))
        self.connect = self.bind(library, "XDspConnectWithMaximumStreamLimit", HANDLE, U32, U32, U32, U32, C.POINTER(HANDLE))
        self.disconnect = self.bind(library, "XDspDisconnect", HANDLE)
        self.activate = self.bind(library, "XDspActivate", HANDLE, C.POINTER(Description), C.POINTER(C.POINTER(Completion)), C.POINTER(HANDLE))
        self.deactivate = self.bind(library, "XDspDeactivate", HANDLE)
        self.submit = self.bind(library, "XDspSubmitCommand", HANDLE, C.POINTER(Command), C.POINTER(U32))

    @staticmethod
    def bind(library, name, *args):
        method = getattr(library, name)
        method.argtypes = args
        method.restype = HRESULT
        return method


def buffer(values):
    return (C.c_float * len(values))(*values)


def make_command(input_buffer=None, output_buffer=None, gains=(1.0, 1.0)):
    return Command((C.c_float * 2)(*gains), input_buffer, output_buffer, 0)


def response_layout(frames, taps, trailer=True):
    width = frames * 2
    windows = (max(taps) // frames) + 2 if taps else 0
    values = []
    for window in range(windows):
        start = (window - 1) * frames
        local = [(index - start, value) for index, value in taps.items()
                 if 0 <= index - start < width]
        for bin_index in range(frames):
            value = sum(weight * complex(math.cos(-math.tau * bin_index * index / width),
                                         math.sin(-math.tau * bin_index * index / width))
                        for index, weight in local)
            values.extend((value.real, value.imag))
    if trailer:
        values.extend([0.0] * width)
    encoded = buffer(values)
    if trailer:
        bits = C.cast(encoded, C.POINTER(U32))
        bits[windows * width] = TRAILER_TAG
        bits[windows * width + 1] = 0x7FC00001
    return encoded, windows


def temporal_oracle(frames, history, taps, windows, gains):
    latest = len(history) // frames - 1
    start = latest * frames
    width = frames * 2
    missing_bin = 0.0
    for delay in range(min(windows, latest + 1)):
        earlier = (latest - delay) * frames
        input_bin = sum((-1 if index & 1 else 1) * history[earlier + index]
                        for index in range(frames))
        window_start = (delay - 1) * frames
        response_bin = sum((-1 if (index - window_start) & 1 else 1) * value
                           for index, value in taps.items()
                           if 0 <= index - window_start < width)
        missing_bin += input_bin * response_bin
    for index in range(frames):
        sample = start + index
        direct = sum(weight * history[sample - delay] for delay, weight in taps.items()
                     if 0 <= sample - delay < len(history))
        projection = (-1 if index & 1 else 1) * missing_bin / width
        gain = gains[0] + (gains[1] - gains[0]) * index / frames
        yield 2 * (direct - projection) * gain


DSP = None


class DspTests(unittest.TestCase):
    def open(self, limit=2):
        scratch = C.create_string_buffer(0x10000)
        handle = HANDLE()
        self.assertEqual(DSP.connect(scratch, len(scratch), 16, limit, 2, C.byref(handle)), OK)
        self.assertTrue(handle.value)
        return scratch, handle

    def activate(self, connection, desc):
        completion = C.POINTER(Completion)()
        stream = HANDLE()
        result = DSP.activate(connection, C.byref(desc), C.byref(completion), C.byref(stream))
        return result, completion, stream

    def stream(self, connection, frames, encoded, mode=1, flags=0, channels=1):
        desc = Description(mode, flags, frames, channels, len(encoded), encoded)
        result, status, stream = self.activate(connection, desc)
        self.assertEqual(result, OK)
        self.assertTrue(stream.value)
        self.assertTrue(status)
        self.assertEqual((status.contents.submitted, status.contents.completed,
                          status.contents.reserved, status.contents.result), (0, 0, 0, OK))
        return status, stream

    def submit(self, stream, command, status, expected, result=OK):
        ticket = U32(0)
        self.assertEqual(DSP.submit(stream, C.byref(command), C.byref(ticket)), OK)
        self.assertEqual(ticket.value, expected)
        self.assertEqual((status.contents.submitted, status.contents.completed, status.contents.result),
                         (expected, expected, result))

    def test_validation_and_lifetimes(self):
        self.assertEqual(C.sizeof(Description), 28)
        self.assertEqual(Description.response.offset, 20)
        self.assertEqual(C.sizeof(Command), 32)
        self.assertEqual(Command.output.offset, 16)
        self.assertEqual(C.sizeof(Completion), 16)
        self.assertEqual(Completion.completed.offset, 4)
        self.assertEqual(Completion.result.offset, 12)

        scratch = C.create_string_buffer(0x10000)
        invalid = HANDLE(123)
        self.assertEqual(DSP.connect(scratch, len(scratch), 2, 1, 1, None), INVALID_POINTER)
        for base, size, seconds, streams, channels in (
            (None, len(scratch), 2, 1, 1), (scratch, 1, 2, 1, 1),
            (scratch, len(scratch), 129, 1, 1), (scratch, len(scratch), 2, 257, 1),
            (scratch, len(scratch), 2, 1, 3),
        ):
            invalid.value = 123
            self.assertEqual(DSP.connect(base, size, seconds, streams, channels, C.byref(invalid)), INVALID_ARGUMENT)
            self.assertIsNone(invalid.value)

        scratch, connection = self.open(1)
        try:
            sample_response = buffer([0.5])
            invalid_descriptions = (
                Description(1, 0, 256, 1, 0, None),
                Description(1, 2, 1024, 1, 0, None),
                Description(1, 4, 1024, 1, 0, None),
                Description(2, 0, 1024, 2, 0, None),
                Description(1, 0, 1024, 1, len(sample_response), sample_response),
                Description(1, 0, 1024, 1, 2048, None),
                Description(1, 0, 1024, 1, 0xFFFF_FFFF, sample_response),
            )
            for desc in invalid_descriptions:
                completed = C.cast(C.c_void_p(1), C.POINTER(Completion))
                handle = HANDLE(1)
                self.assertEqual(DSP.activate(connection, C.byref(desc), C.byref(completed), C.byref(handle)), INVALID_ARGUMENT)
                self.assertFalse(completed)
                self.assertIsNone(handle.value)

            desc = Description(1, 0, 512, 1, 0, None)
            result, completed, stream = self.activate(connection, desc)
            self.assertEqual(result, OK)
            self.assertEqual(self.activate(connection, desc)[0], OUT_OF_MEMORY)
            self.assertEqual(DSP.disconnect(connection), OK)
            self.assertEqual(DSP.disconnect(connection), INVALID_ARGUMENT)
            self.assertEqual(self.activate(connection, desc)[0], INVALID_ARGUMENT)

            samples = buffer([1.0] * 512)
            self.submit(stream, make_command(samples, samples), completed, 1)
            self.assertEqual(list(samples), [0.0] * 512)
            self.assertEqual(DSP.deactivate(stream), OK)
            self.assertEqual(DSP.deactivate(stream), INVALID_ARGUMENT)
            ticket = U32(99)
            command = make_command()
            self.assertEqual(DSP.submit(stream, C.byref(command), C.byref(ticket)), INVALID_ARGUMENT)
            self.assertEqual(ticket.value, 0)
        finally:
            DSP.disconnect(connection)

        scratch, connection = self.open(1)
        first_status, first = self.stream(connection, 512, buffer([]))
        self.assertEqual(DSP.deactivate(first), OK)
        second_status, second = self.stream(connection, 512, buffer([]))
        self.assertNotEqual(first.value, second.value)
        self.submit(second, make_command(), second_status, 1)
        self.assertEqual(DSP.deactivate(second), OK)
        self.assertEqual(DSP.disconnect(connection), OK)

    def test_partitioned_response_and_gain_ramps(self):
        for frames in (512, 1024):
            with self.subTest(frames=frames):
                taps = {0: 0.5, 7: -0.25, frames - 2: 0.3,
                        frames + 5: -0.1, 2 * frames + 13: 0.22}
                encoded, windows = response_layout(frames, taps)
                scratch, connection = self.open()
                status, stream = self.stream(connection, frames, encoded)
                try:
                    for index in range(len(encoded)):
                        encoded[index] = 0.0
                    history = []
                    for block_index in range(13):
                        if block_index == 0:
                            values = [1.0] + [0.0] * (frames - 1)
                        elif block_index < 8:
                            values = [0.3 * math.sin(index * 0.17 + block_index * 0.21)
                                      + 0.16 * (-1 if index & 1 else 1) for index in range(frames)]
                        else:
                            values = [0.0] * frames
                        input_buffer = buffer(values)
                        history.extend(list(input_buffer))
                        gains = (0.25, 1.25) if block_index % 2 else (1.0, 1.0)
                        output = input_buffer if block_index == 3 else buffer([999.0] * frames)
                        self.submit(stream, make_command(input_buffer, output, gains), status, block_index + 1)
                        expected = list(temporal_oracle(frames, history, taps, windows, gains))
                        error = max(abs(actual - wanted) for actual, wanted in zip(output, expected))
                        self.assertLess(error, 2e-5, f"frames={frames} block={block_index}")
                    self.assertTrue(all(value == 0.0 for value in output))
                finally:
                    self.assertEqual(DSP.deactivate(stream), OK)
                    self.assertEqual(DSP.disconnect(connection), OK)

    def test_invalid_arguments_and_unimplemented_completion(self):
        scratch, connection = self.open()
        status, stream = self.stream(connection, 512, buffer([]))
        try:
            rejected = U32(123)
            bad = make_command(gains=(math.nan, 1.0))
            self.assertEqual(DSP.submit(stream, C.byref(bad), C.byref(rejected)), INVALID_ARGUMENT)
            self.assertEqual(rejected.value, 0)
            self.assertEqual(status.contents.submitted, 0)
            unaligned = C.create_string_buffer(16)
            bad = make_command()
            bad.input = C.cast(C.byref(unaligned, 1), FLOATS)
            self.assertEqual(DSP.submit(stream, C.byref(bad), None), INVALID_ARGUMENT)
            self.assertEqual(status.contents.completed, 0)
            self.submit(stream, make_command(), status, 1)
        finally:
            self.assertEqual(DSP.deactivate(stream), OK)

        for mode, flags, channels in ((1, 2, 2), (2, 0, 1)):
            status, stream = self.stream(connection, 1024, buffer([]), mode, flags, channels)
            try:
                samples = buffer([1.0] * (1024 * channels))
                self.submit(stream, make_command(samples, samples), status, 1, NOT_IMPLEMENTED)
                self.assertEqual(list(samples), [0.0] * len(samples))
                self.submit(stream, make_command(), status, 2)
            finally:
                self.assertEqual(DSP.deactivate(stream), OK)
        self.assertEqual(DSP.disconnect(connection), OK)

    def test_nonfinite_samples_and_terminal_response(self):
        frames = 512
        encoded, windows = response_layout(frames, {0: 0.25, 4: 0.5})
        encoded[1] = math.nan
        scratch, connection = self.open()
        status, stream = self.stream(connection, frames, encoded)
        try:
            inputs = [0.0] * frames
            inputs[0] = 1.0
            inputs[7] = math.nan
            inputs[11] = math.inf
            output = buffer([999.0] * frames)
            self.submit(stream, make_command(buffer(inputs), output), status, 1)
            sanitized = [value if math.isfinite(value) else 0.0 for value in inputs]
            expected = temporal_oracle(frames, sanitized, {0: 0.25, 4: 0.5}, windows, (1.0, 1.0))
            self.assertLess(max(abs(found - wanted) for found, wanted in zip(output, expected)), 2e-5)
        finally:
            self.assertEqual(DSP.deactivate(stream), OK)

        encoded, _ = response_layout(frames, {})
        status, stream = self.stream(connection, frames, encoded)
        try:
            output = buffer([1.0] * frames)
            self.submit(stream, make_command(buffer([0.75] * frames), output), status, 1)
            self.assertEqual(list(output), [0.0] * frames)
        finally:
            self.assertEqual(DSP.deactivate(stream), OK)
            self.assertEqual(DSP.disconnect(connection), OK)

    def test_parallel_submission_and_teardown(self):
        scratch, connection = self.open()
        status, stream = self.stream(connection, 512, buffer([]))
        workers = 5
        iterations = 160
        start = threading.Barrier(workers)

        def submit_blocks():
            tickets = []
            output = buffer([123.0] * 512)
            start.wait()
            for _ in range(iterations):
                output[0] = 123.0
                command = make_command(None, output)
                token = U32()
                self.assertEqual(DSP.submit(stream, C.byref(command), C.byref(token)), OK)
                self.assertTrue(all(value == 0.0 for value in output))
                tickets.append(token.value)
            return tickets

        with ThreadPoolExecutor(max_workers=workers) as executor:
            futures = [executor.submit(submit_blocks) for _ in range(workers)]
            observed = 0
            while not all(future.done() for future in futures):
                completed = status.contents.completed
                submitted = status.contents.submitted
                self.assertGreaterEqual(completed, observed)
                self.assertGreaterEqual(submitted, completed)
                observed = completed
                time.sleep(0)
            tickets = [item for future in futures for item in future.result()]
        self.assertEqual(sorted(tickets), list(range(1, (workers * iterations) + 1)))
        self.assertEqual(status.contents.completed, workers * iterations)
        self.assertEqual(DSP.deactivate(stream), OK)
        self.assertEqual(DSP.disconnect(connection), OK)

        scratch, connection = self.open()
        encoded, _ = response_layout(1024, {0: 0.25, 2049: 0.25})
        status, stream = self.stream(connection, 1024, encoded)
        first_input = buffer([0.5] * 1024)
        first_output = buffer([0.0] * 1024)
        self.submit(stream, make_command(first_input, first_output), status, 1)
        race = threading.Barrier(workers + 1)

        def race_submissions():
            block = buffer([0.25] * 1024)
            output = buffer([0.0] * 1024)
            command = make_command(block, output)
            outcomes = []
            race.wait()
            for _ in range(32):
                token = U32()
                code = DSP.submit(stream, C.byref(command), C.byref(token))
                self.assertIn(code, (OK, INVALID_ARGUMENT))
                outcomes.append(code)
            return outcomes

        with ThreadPoolExecutor(max_workers=workers) as executor:
            futures = [executor.submit(race_submissions) for _ in range(workers)]
            race.wait()
            self.assertEqual(DSP.disconnect(connection), OK)
            self.assertEqual(DSP.deactivate(stream), OK)
            for future in futures:
                self.assertEqual(len(future.result()), 32)
        self.assertEqual(DSP.deactivate(stream), INVALID_ARGUMENT)
        self.assertEqual(DSP.submit(stream, C.byref(make_command()), None), INVALID_ARGUMENT)


def benchmark():
    frames = 1024
    taps = {index * frames + 19: 0.4 / (index + 1) for index in range(48)}
    encoded, windows = response_layout(frames, taps)
    tests = DspTests()
    scratch, connection = tests.open()
    status, stream = tests.stream(connection, frames, encoded)
    source = buffer([math.sin(index * 0.017) for index in range(frames)])
    output = buffer([0.0] * frames)
    command = make_command(source, output)
    durations = []
    try:
        for index in range(240):
            before = time.perf_counter_ns()
            tests.submit(stream, command, status, index + 1)
            elapsed = time.perf_counter_ns() - before
            if index >= 64:
                durations.append(elapsed / 1e6)
        durations.sort()
        print(f"DSP {frames} frames, {windows} response windows, {len(durations)} samples: "
              f"median={statistics.median(durations):.3f} ms, "
              f"p95={durations[math.ceil(0.95 * len(durations)) - 1]:.3f} ms, "
              f"p99={durations[math.ceil(0.99 * len(durations)) - 1]:.3f} ms")
    finally:
        tests.assertEqual(DSP.deactivate(stream), OK)
        tests.assertEqual(DSP.disconnect(connection), OK)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description="Verify synthetic XDsp ABI and convolution behavior.")
    parser.add_argument("dll", type=Path)
    parser.add_argument("--benchmark", action="store_true")
    options = parser.parse_args()
    DSP = Dsp(options.dll)
    result = unittest.TextTestRunner(verbosity=2).run(unittest.defaultTestLoader.loadTestsFromTestCase(DspTests))
    if not result.wasSuccessful():
        raise SystemExit(1)
    if options.benchmark:
        benchmark()
