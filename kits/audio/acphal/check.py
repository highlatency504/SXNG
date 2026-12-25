import argparse
import ctypes as c
import runpy
import threading
import time
import unittest
from pathlib import Path


DLL = None
REQUIRE_CODEC = False
U32 = c.c_uint32
U64 = c.c_uint64
HR = c.c_int32
PTR = c.c_void_p
OK = 0
INVALID = c.c_int32(0x80070057).value
POINTER = c.c_int32(0x80004003).value
FAIL = c.c_int32(0x80004005).value
NOT_IMPLEMENTED = c.c_int32(0x80004001).value
OUT_OF_MEMORY = c.c_int32(0x8007000E).value
ALREADY_CREATED = c.c_int32(0x8ACA0001).value
NOT_CREATED = c.c_int32(0x8ACA0002).value
CACHED_BYTES = 8192
NON_CACHED_BYTES = 4096


class HeapState(c.Structure):
    _fields_ = [(name, U32) for name in (
        "bytes_free", "bytes_allocated", "bytes_lost", "largest_free_block", "allocations"
    )]


class ShapeContexts(c.Structure):
    _pack_ = 1
    _fields_ = [("counts", U32 * 6), ("arrays", PTR * 6), ("addresses", U32 * 6)]


class Message(c.Structure):
    _fields_ = [("kind", U32), ("dropped", U32), ("timestamp_us", U32), ("payload", c.c_ubyte * 16)]


def bind(name, result, *arguments):
    function = getattr(DLL, name)
    function.restype = result
    function.argtypes = arguments
    return function


def method(handle, index, result, *arguments):
    table = c.cast(handle, c.POINTER(c.POINTER(PTR))).contents
    return c.WINFUNCTYPE(result, PTR, *arguments)(table[index])


class Hal:
    def __init__(self):
        self.handle = PTR()
        result = bind("AcpHalCreate", HR, c.POINTER(PTR))(c.byref(self.handle))
        if result != OK or not self.handle.value:
            raise RuntimeError(f"AcpHalCreate returned {result:#x}")
        self.connect = method(self.handle, 0, HR, U32, U32)
        self.disconnect = method(self.handle, 1, HR)
        self.submit = method(self.handle, 2, HR, U32, U64, U32, PTR, U32)
        self.pop = method(self.handle, 3, c.c_bool, c.POINTER(Message))
        self.count = method(self.handle, 4, U32)
        self.release = method(self.handle, 5, None)

    def command(self, command, words, identifier=0, notification=0):
        payload = (U32 * len(words))(*words) if words else None
        return self.submit(self.handle, command, identifier, 0, payload, notification)

    def next_message(self):
        output = Message()
        if not self.pop(self.handle, c.byref(output)):
            raise AssertionError("Expected a queued message")
        return output

    def close(self):
        self.release(self.handle)


class AcpHalCheck(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.create = staticmethod(bind("ApuCreateHeap", HR, U32, U32))
        cls.allocate = staticmethod(bind("ApuAlloc", HR, c.POINTER(PTR), c.POINTER(U32), U32, U32, U32))
        cls.free = staticmethod(bind("ApuFree", None, PTR))
        cls.map_host = staticmethod(bind("ApuMapApuAddress", PTR, U32))
        cls.map_device = staticmethod(bind("ApuMapVirtualAddress", U32, PTR))
        cls.valid = staticmethod(bind("ApuIsVirtualAddressValid", c.c_bool, PTR, U32))
        cls.heap_state = staticmethod(bind("ApuHeapGetState", HR, c.POINTER(HeapState), U32))
        cls.allocate_shape = staticmethod(bind("AcpHalAllocateShapeContexts", HR, c.POINTER(ShapeContexts)))
        cls.release_shape = staticmethod(bind("AcpHalReleaseShapeContexts", HR))
        if cls.heap_state(c.byref(HeapState()), 1) != NOT_CREATED:
            raise AssertionError("The heap must start uninitialized")
        if cls.create(0, 0) != INVALID or cls.create(0xffffffff, 1) != INVALID:
            raise AssertionError("Invalid heap sizes must be rejected")
        if cls.create(CACHED_BYTES, NON_CACHED_BYTES) != OK:
            raise AssertionError("Could not create separate APU pools")
        if cls.create(CACHED_BYTES, NON_CACHED_BYTES) != ALREADY_CREATED:
            raise AssertionError("Heap creation must be one-shot")

    def allocate_block(self, size, alignment=16, flags=0):
        host, device = PTR(), U32()
        self.assertEqual(self.allocate(c.byref(host), c.byref(device), size, alignment, flags), OK)
        self.addCleanup(self.free, host)
        return host, device.value

    def state(self, flags):
        result = HeapState()
        self.assertEqual(self.heap_state(c.byref(result), flags), OK)
        return tuple(getattr(result, name) for name, _ in result._fields_)

    def test_pool_budgets_mapping_and_fragmentation(self):
        self.assertEqual(self.state(1), (CACHED_BYTES, 0, 0, CACHED_BYTES, 0))
        self.assertEqual(self.state(2), (NON_CACHED_BYTES, 0, 0, NON_CACHED_BYTES, 0))
        first, first_device = self.allocate_block(48, 32, 1)
        second, second_device = self.allocate_block(32, 64, 0)
        other, other_device = self.allocate_block(64, 64, 2)
        self.assertEqual(first_device % 32, 0)
        self.assertEqual(second_device % 64, 0)
        self.assertGreaterEqual(other_device - first_device, CACHED_BYTES)
        self.assertEqual(c.string_at(first, 48), bytes(48))
        c.memmove(first.value + 8, b"DATA", 4)
        self.assertEqual(self.map_device(first.value + 8), first_device + 8)
        self.assertEqual(c.string_at(self.map_host(first_device + 8), 4), b"DATA")
        self.assertIsNone(self.map_host(first_device + 48))
        self.assertFalse(self.valid(first.value + 1, 4))
        self.assertTrue(self.valid(first, 32))
        self.assertEqual(self.state(1)[:2], (CACHED_BYTES - 80, 80))
        self.assertEqual(self.state(1)[3], CACHED_BYTES - 96)
        self.assertEqual(self.state(2)[:2], (NON_CACHED_BYTES - 64, 64))
        rejected, address = PTR(1), U32(123)
        self.assertEqual(self.allocate(c.byref(rejected), c.byref(address), NON_CACHED_BYTES, 16, 2), OUT_OF_MEMORY)
        self.assertFalse(rejected.value)
        self.assertEqual(address.value, 0)
        self.assertEqual(self.allocate(c.byref(rejected), c.byref(address), 8, 3, 0), INVALID)
        self.assertEqual(self.allocate(c.byref(rejected), c.byref(address), 8, 4, 8), INVALID)
        self.free(first)
        first.value = None
        reused, reused_device = self.allocate_block(48, 32, 1)
        self.assertEqual(reused_device, first_device)
        self.assertEqual(c.string_at(reused, 48), bytes(48))
        self.assertEqual(self.map_device(other), other_device)

    def test_shape_atomic_reservation_and_release(self):
        before = self.state(1)
        failed = ShapeContexts()
        failed.counts[:] = (1, 64, 0, 0, 0, 0)
        self.assertEqual(self.allocate_shape(c.byref(failed)), OUT_OF_MEMORY)
        self.assertEqual(tuple(failed.addresses), (0,) * 6)
        self.assertEqual(self.state(1), before)
        failed.counts[:] = (0xffffffff, 0, 0, 0, 0, 0)
        self.assertEqual(self.allocate_shape(c.byref(failed)), OUT_OF_MEMORY)
        self.assertEqual(self.state(1), before)
        request = ShapeContexts()
        request.counts[:] = (2, 1, 0, 3, 2, 1)
        self.assertEqual(c.sizeof(request), 96)
        self.assertEqual(self.allocate_shape(c.byref(request)), OK)
        self.addCleanup(self.must_release_shape)
        sizes = (64, 256, 0, 48, 128, 256)
        for size, host, device in zip(sizes, request.arrays, request.addresses):
            if size == 0:
                self.assertFalse(host)
                self.assertEqual(device, 0)
                continue
            self.assertEqual(host % 256, 0)
            self.assertEqual(device % 256, 0)
            self.assertEqual(c.string_at(host, size), bytes(size))
            self.assertEqual(self.map_host(device + size - 1), host + size - 1)
        self.assertEqual(self.state(1)[1], sum(sizes))
        self.assertEqual(self.allocate_shape(c.byref(ShapeContexts())), FAIL)
        c.set_last_error(0)
        self.free(request.arrays[0])
        self.assertEqual(c.get_last_error(), 487)
        self.assertEqual(self.map_host(request.addresses[0]), request.arrays[0])
        self.assertEqual(self.release_shape(), OK)
        self.assertEqual(self.release_shape(), FAIL)
        self.assertEqual(self.state(1), before)
        for device in request.addresses:
            self.assertIsNone(self.map_host(device))

    def must_release_shape(self):
        result = self.release_shape()
        self.assertIn(result, (OK, FAIL))

    def test_message_lifecycle_and_notification_ranges(self):
        self.assertEqual(bind("AcpHalCreate", HR, c.POINTER(PTR))(None), POINTER)
        hal = Hal()
        self.addCleanup(hal.close)
        self.assertEqual(hal.connect(hal.handle, 0, 4), INVALID)
        self.assertEqual(hal.command(2, (0x92,)), FAIL)
        self.assertEqual(hal.connect(hal.handle, 8, 2), OK)
        self.assertEqual(hal.connect(hal.handle, 8, 2), FAIL)
        host, device = self.allocate_block(8, 4)
        notification = U32.from_address(host.value)
        self.assertEqual(hal.command(2, (0x92,), notification=device), OK)
        self.assertEqual(notification.value, 1)
        notification.value = 0
        self.assertEqual(hal.command(3, (0x92,), notification=device + 1), INVALID)
        self.assertEqual(notification.value, 0)
        self.assertEqual(hal.command(3, (0x92,), notification=device + 8), INVALID)
        self.assertEqual(hal.command(99, (0,), identifier=9, notification=device), NOT_IMPLEMENTED)
        self.assertEqual(notification.value, 0)
        self.assertEqual(hal.count(hal.handle), 0)
        identifier = 0x1234567887654321
        self.assertEqual(hal.command(1, (0, 17), identifier, device), OK)
        self.assertEqual(notification.value, 1)
        self.assertEqual(hal.count(hal.handle), 2)
        self.assertFalse(hal.pop(hal.handle, None))
        graph, completion = hal.next_message(), hal.next_message()
        self.assertEqual(graph.kind, 2)
        self.assertEqual(bytes(graph.payload[:4]), (17).to_bytes(4, "little"))
        self.assertEqual(completion.kind, 0x10)
        self.assertEqual(int.from_bytes(bytes(completion.payload[4:12]), "little"), identifier)
        self.assertGreaterEqual(completion.timestamp_us, graph.timestamp_us)
        self.assertEqual(hal.disconnect(hal.handle), OK)
        self.assertEqual(hal.next_message().kind, 0x80)
        self.assertEqual(hal.disconnect(hal.handle), FAIL)
        self.assertEqual(hal.connect(hal.handle, 8, 2), OK)
        self.assertEqual(hal.command(2, (0,), 7), OK)
        self.assertEqual(hal.count(hal.handle), 0)

    def test_bounded_queue_and_dropped_message_count(self):
        hal = Hal()
        self.addCleanup(hal.close)
        self.assertEqual(hal.connect(hal.handle, 1, 1), OK)
        self.assertEqual(hal.command(2, (0x10,)), OK)
        for identifier in range(1, 4):
            self.assertEqual(hal.command(2, (0x10,), identifier), OK)
        self.assertEqual(hal.count(hal.handle), 1)
        self.assertEqual(hal.next_message().dropped, 0)
        self.assertEqual(hal.command(2, (0x10,), 4), OK)
        message = hal.next_message()
        self.assertEqual(message.dropped, 2)
        self.assertEqual(int.from_bytes(bytes(message.payload[4:12]), "little"), 4)
        self.assertEqual(hal.count(hal.handle), 0)

    def test_xma_command_and_worker_lifecycle(self):
        hal = Hal()
        self.addCleanup(hal.close)
        self.assertEqual(hal.connect(hal.handle, 8, 8), OK)
        self.assertEqual(hal.command(2, (0x10,)), OK)
        self.assertEqual(hal.command(7, (0,)), FAIL)
        request = ShapeContexts()
        request.counts[4] = 2
        self.assertEqual(self.allocate_shape(c.byref(request)), OK)
        self.addCleanup(self.must_release_shape)
        self.assertEqual(hal.command(7, (2,), 1), INVALID)
        self.assertEqual(hal.command(8, (4,), 2), INVALID)
        self.assertEqual(hal.command(7, (), 3), POINTER)
        self.assertEqual(hal.count(hal.handle), 0)
        self.assertEqual(hal.command(7, (0,), 4), OK)
        self.assertEqual(hal.next_message().kind, 0x10)
        self.assertEqual(self.release_shape(), OK)
        self.assertEqual(hal.command(7, (0,)), FAIL)
        self.assertEqual(self.allocate_shape(c.byref(request)), OK)
        self.assertEqual(hal.command(8, (3,), 5), OK)
        self.assertEqual(hal.next_message().kind, 0x10)
        self.assertEqual(self.release_shape(), OK)

    def test_xma_runtime_decodes_real_packet_into_ring(self):
        plugin = Path(str(DLL._name)).with_name("sxng-xma-codec.dll")
        if not plugin.is_file():
            if REQUIRE_CODEC:
                self.fail("The required XMA2 codec plugin is missing")
            self.skipTest("Optional XMA2 codec plugin is not installed")
        fixture = runpy.run_path(str(Path(__file__).resolve().parents[1] / "xma-codec/fixture.py"))
        packet = fixture["silent_packet"](1)
        samples = fixture["DRAINED_FRAMES"]
        ring_blocks = 8
        block_bytes = 256
        samples_per_block = block_bytes // 2
        total_blocks = (samples + samples_per_block - 1) // samples_per_block
        self.assertEqual(total_blocks % ring_blocks, 0)
        hal = Hal()
        self.addCleanup(hal.close)
        self.assertEqual(hal.connect(hal.handle, 16, 8), OK)
        source, source_device = self.allocate_block(len(packet), 2048)
        destination, destination_device = self.allocate_block(ring_blocks * block_bytes, 256)
        c.memmove(source, packet, len(packet))
        c.memset(destination, 0x5a, ring_blocks * block_bytes)
        request = ShapeContexts()
        request.counts[4] = 1
        self.assertEqual(self.allocate_shape(c.byref(request)), OK)
        self.addCleanup(self.must_release_shape)
        words = (U32 * 16).from_address(request.arrays[4])
        words[0] = 1 | (1 << 20) | (ring_blocks << 22)
        words[1] = (3 << 27) | (1 << 31)
        words[2] = 32
        words[5] = source_device
        words[7] = destination_device
        self.assertEqual(hal.command(5, (0,)), OK)

        def verify_input_status():
            status = words[2] >> 26
            self.assertIn(status, (0, 0x24))
            if status == 0x24:
                self.assertEqual((words[0] >> 20) & 3, 0)

        for batch in range(total_blocks // ring_blocks):
            deadline = time.monotonic() + 5.0
            while words[1] & (1 << 31) and time.monotonic() < deadline:
                verify_input_status()
                time.sleep(0.002)
            self.assertFalse(words[1] & (1 << 31), f"Ring never filled in batch {batch}")
            verify_input_status()
            self.assertEqual(words[0] >> 27, words[9] & 31)
            self.assertEqual(c.string_at(destination, ring_blocks * block_bytes), bytes(ring_blocks * block_bytes))
            c.memset(destination, 0x5a, ring_blocks * block_bytes)
            self.assertEqual(hal.command(18, (0, ring_blocks)), OK)
        time.sleep(0.1)
        self.assertEqual((words[0] >> 20) & 3, 0)
        self.assertEqual(words[2] >> 26, 0x24)
        self.assertTrue(words[1] & (1 << 31))
        self.assertEqual(c.string_at(destination, ring_blocks * block_bytes), bytes([0x5a]) * (ring_blocks * block_bytes))
        self.assertEqual(hal.command(7, (0,)), OK)
        self.assertEqual(self.release_shape(), OK)

    def test_concurrent_submission_and_released_interface(self):
        hal = Hal()
        self.addCleanup(hal.close)
        self.assertEqual(hal.connect(hal.handle, 16, 500), OK)
        self.assertEqual(hal.command(2, (0x10,)), OK)
        errors = []

        def worker(index):
            for step in range(100):
                result = hal.command(2, (0x10,), index * 100 + step + 1)
                if result != OK:
                    errors.append(result)

        workers = [threading.Thread(target=worker, args=(index,)) for index in range(4)]
        for thread in workers:
            thread.start()
        for thread in workers:
            thread.join()
        self.assertFalse(errors)
        self.assertEqual(hal.count(hal.handle), 400)
        identifiers = set()
        while hal.count(hal.handle):
            message = hal.next_message()
            self.assertEqual(message.dropped, 0)
            identifiers.add(int.from_bytes(bytes(message.payload[4:12]), "little"))
        self.assertEqual(identifiers, set(range(1, 401)))
        hal.close()
        self.assertEqual(hal.command(2, (0x10,), 1), INVALID)
        self.assertEqual(hal.count(hal.handle), 0)


class LargeHeapCheck(unittest.TestCase):
    def test_large_pool_budgets_are_available_for_allocations(self):
        create = bind("ApuCreateHeap", HR, U32, U32)
        allocate = bind("ApuAlloc", HR, c.POINTER(PTR), c.POINTER(U32), U32, U32, U32)
        free = bind("ApuFree", None, PTR)
        heap_state = bind("ApuHeapGetState", HR, c.POINTER(HeapState), U32)
        cached, non_cached = 512 << 20, 2 << 20
        self.assertEqual(create(cached, non_cached), OK)
        self.assertEqual(create(cached, non_cached), ALREADY_CREATED)
        device_addresses = []
        for pool, capacity in ((1, cached), (2, non_cached)):
            state = HeapState()
            self.assertEqual(heap_state(c.byref(state), pool), OK)
            self.assertEqual(tuple(getattr(state, name) for name, _ in state._fields_),
                             (capacity, 0, 0, capacity, 0))
            host, device = PTR(), U32()
            self.assertEqual(allocate(c.byref(host), c.byref(device), 256, 256, pool), OK)
            self.addCleanup(free, host)
            self.assertEqual(c.string_at(host, 256), bytes(256))
            device_addresses.append(device.value)
        self.assertEqual(device_addresses[1] - device_addresses[0], cached)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("dll", type=Path)
    parser.add_argument("--require-codec", action="store_true")
    parser.add_argument("--large-heap", action="store_true")
    args = parser.parse_args()
    REQUIRE_CODEC = args.require_codec
    DLL = c.WinDLL(str(args.dll.resolve(strict=True)), use_last_error=True)
    case = LargeHeapCheck if args.large_heap else AcpHalCheck
    suite = unittest.defaultTestLoader.loadTestsFromTestCase(case)
    raise SystemExit(0 if unittest.TextTestRunner(verbosity=2).run(suite).wasSuccessful() else 1)
