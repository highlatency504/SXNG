import ctypes as c
import sys
from pathlib import Path

from fixture import DRAINED_FRAMES, NORMAL_FRAMES, PACKET_BYTES, silent_packet

OK, UNAVAILABLE, INVALID_DATA, OUTPUT_LIMIT, FAILURE = range(5)
SENTINEL = 12345


class Api:
    def __init__(self, path: Path):
        self.library = c.CDLL(str(path.resolve(strict=True)), winmode=0x900)
        self.version = self.bind("sxng_xma_abi_version", c.c_uint32, [])
        assert self.version() == 1
        self.create = self.bind(
            "sxng_xma_create", c.c_int32, [c.c_uint32, c.c_uint32, c.POINTER(c.c_void_p)]
        )
        output = [c.POINTER(c.c_int16), c.c_uint32, c.POINTER(c.c_uint32)]
        self.decode = self.bind(
            "sxng_xma_decode_packet", c.c_int32,
            [c.c_void_p, c.POINTER(c.c_uint8), c.c_uint32, *output],
        )
        self.receive = self.bind("sxng_xma_receive", c.c_int32, [c.c_void_p, *output])
        self.flush = self.bind("sxng_xma_flush", c.c_int32, [c.c_void_p, *output])
        self.reset = self.bind("sxng_xma_reset", c.c_int32, [c.c_void_p])
        self.destroy = self.bind("sxng_xma_destroy", None, [c.c_void_p])

    def bind(self, name, result, arguments):
        function = getattr(self.library, name)
        function.restype = result
        function.argtypes = arguments
        return function


class Voice:
    def __init__(self, api, rate, channels):
        self.api = api
        self.handle = c.c_void_p()
        self.channels = channels
        assert api.create(rate, channels, c.byref(self.handle)) == OK
        assert self.handle.value

    def __enter__(self):
        return self

    def __exit__(self, *_):
        self.api.destroy(self.handle)

    def invoke(self, call, *arguments, capacity=4096):
        output = (c.c_int16 * (capacity + 2))(*([SENTINEL] * (capacity + 2)))
        written = c.c_uint32(0xFFFFFFFF)
        result = call(self.handle, *arguments, output, capacity, c.byref(written))
        count = written.value
        assert count <= capacity
        assert count % self.channels == 0
        assert all(value == SENTINEL for value in output[count:]), (result, count, capacity)
        if result != OK:
            assert count == 0
        return result, list(output[:count])

    def decode(self, packet, capacity=4096):
        data = (c.c_uint8 * len(packet)).from_buffer_copy(packet)
        return self.invoke(self.api.decode, data, len(packet), capacity=capacity)

    def receive(self, capacity=4096):
        return self.invoke(self.api.receive, capacity=capacity)

    def flush(self, capacity=4096):
        return self.invoke(self.api.flush, capacity=capacity)

    def reset(self):
        assert self.api.reset(self.handle) == OK


def drain(operation, max_samples, capacity):
    collected = []
    while True:
        status, samples = operation(capacity)
        assert status == OK
        if not samples:
            return collected
        assert len(collected) + len(samples) <= max_samples
        collected.extend(samples)


def valid_decode(voice, capacity):
    packet = silent_packet(voice.channels)
    status, samples = voice.decode(packet, capacity)
    assert status == OK
    samples.extend(drain(voice.receive, DRAINED_FRAMES * voice.channels, capacity))
    assert len(samples) == NORMAL_FRAMES * voice.channels, len(samples)
    assert all(value == 0 for value in samples)
    samples.extend(drain(voice.flush, DRAINED_FRAMES * voice.channels, capacity))
    assert len(samples) == DRAINED_FRAMES * voice.channels, len(samples)
    assert all(value == 0 for value in samples)
    assert voice.receive(capacity) == (OK, [])
    assert voice.flush(capacity) == (OK, [])
    assert voice.decode(packet, capacity) == (INVALID_DATA, [])
    return samples


def check_invalid(api):
    for rate, channels in ((0, 1), (96000, 2), (48000, 0), (48000, 3)):
        handle = c.c_void_p(1)
        assert api.create(rate, channels, c.byref(handle)) == INVALID_DATA
        assert handle.value is None
    with Voice(api, 48000, 2) as voice:
        packet = silent_packet(2)
        assert voice.decode(packet[:-1]) == (INVALID_DATA, [])
        assert voice.decode(packet + b"\0") == (INVALID_DATA, [])
        assert voice.decode(bytes(PACKET_BYTES)) == (INVALID_DATA, [])
        malformed = bytearray(packet)
        malformed[4] = 0
        malformed[5] &= 1
        assert voice.decode(malformed) == (INVALID_DATA, [])
        malformed[4] = 0xFF
        malformed[5] |= 0xFE
        assert voice.decode(malformed) == (INVALID_DATA, [])
        malformed = bytearray(packet)
        malformed[:3] = bytes([255, 255, 248])
        assert voice.decode(malformed) == (INVALID_DATA, [])
        assert voice.decode(packet, 1) == (OUTPUT_LIMIT, [])
        assert voice.receive() == (OK, [])
        assert voice.flush() == (OK, [])
        assert voice.flush() == (OK, [])
        voice.reset()
        valid_decode(voice, 4096)
    print("PASS invalid format and packet boundaries, empty stream, reset recovery")


def check_all_formats(api):
    for rate in (24000, 32000, 44100, 48000):
        for channels in (1, 2):
            with Voice(api, rate, channels) as voice:
                valid_decode(voice, 4096)
    print("PASS generated valid XMA2 silent frames at every supported rate and channel count")


def check_backpressure(api):
    with Voice(api, 48000, 2) as voice:
        packet = silent_packet(2)
        status, first = voice.decode(packet, 257)
        assert status == OK and len(first) == 256
        assert voice.decode(packet, 257) == (OUTPUT_LIMIT, [])
        samples = first + drain(voice.receive, DRAINED_FRAMES * 2, 257)
        assert len(samples) == NORMAL_FRAMES * 2
        samples.extend(drain(voice.flush, DRAINED_FRAMES * 2, 257))
        assert len(samples) == DRAINED_FRAMES * 2
        assert all(value == 0 for value in samples)
        voice.reset()
        assert valid_decode(voice, 257) == samples
        voice.reset()
        assert voice.decode(packet, 257)[0] == OK
        voice.reset()
        assert voice.receive(257) == (OK, [])
        assert valid_decode(voice, 257) == samples
    print("PASS bounded output, unconsumed packet on backpressure, reset and deterministic replay")


def check_isolation(api):
    with Voice(api, 48000, 1) as first, Voice(api, 32000, 2) as second:
        status, samples = first.decode(silent_packet(1), 129)
        assert status == OK and samples
        assert second.receive(129) == (OK, [])
        valid_decode(second, 129)
        samples.extend(drain(first.receive, DRAINED_FRAMES, 129))
        samples.extend(drain(first.flush, DRAINED_FRAMES, 129))
        assert len(samples) == DRAINED_FRAMES and all(value == 0 for value in samples)
    print("PASS independent simultaneous voice state")


def main():
    api = Api(Path(sys.argv[1]))
    check_invalid(api)
    check_all_formats(api)
    check_backpressure(api)
    check_isolation(api)
    print(f"PASS XMA2 decoded {NORMAL_FRAMES} normal frames and {DRAINED_FRAMES} total frames per valid fixture; PCM samples exactly zero")


if __name__ == "__main__":
    main()
