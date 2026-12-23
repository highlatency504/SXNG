import argparse
from array import array
import ctypes as c
from pathlib import Path
import unittest

from check_device import (
    COMMAND_ALLOCATOR, COMMAND_QUEUE, FENCE, HR, OUT, PTR, U32, XBOX_GRAPHICS_LIST6,
    HeapProperties, ListDescX, QueueDesc, bind, exports, guid, make_device, method,
)
from check_abi import INVALID_ARGUMENT, NOT_IMPLEMENTED, VirtualConfig


RESOURCE = "696442be-a72e-4059-bc79-5b5c98040fad"
ADDRESS = c.c_size_t
COPY_BYTES = 4 << 20
DIRECTORY = None


class BufferDesc(c.Structure):
    _fields_ = [
        ("dimension", U32), ("alignment", c.c_uint64), ("width", c.c_uint64), ("height", U32),
        ("depth", c.c_uint16), ("mips", c.c_uint16), ("format", U32), ("samples", U32),
        ("quality", U32), ("layout", U32), ("flags", U32),
    ]


class Range(c.Structure):
    _fields_ = [("start", c.c_size_t), ("end", c.c_size_t)]


class AddressBufferDesc(c.Structure):
    _fields_ = BufferDesc._fields_ + [("feedback", U32 * 3)]


class XboxGpuCopy(unittest.TestCase):
    def create_object(self, factory, iid, *args):
        obj = PTR()
        self.assertEqual(factory(*args, guid(iid), c.byref(obj)), 0)
        self.assertTrue(obj.value)
        self.addCleanup(method(obj, 2, U32), obj)
        return obj

    def test_guest_lists_submit_a_four_mebibyte_copy_and_recycle_after_the_fence(self):
        modules, create = exports(DIRECTORY)
        device = make_device(create)
        self.addCleanup(method(device, 2, U32), device)
        create_buffer = method(device, 27, HR, PTR, U32, PTR, U32, PTR, PTR, OUT)
        desc = BufferDesc(1, 0, COPY_BYTES, 1, 1, 1, 0, 1, 0, 1, 0)
        self.assertEqual(c.sizeof(desc), 56)
        upload = self.create_object(create_buffer, RESOURCE, device, c.byref(HeapProperties(2, 0, 0, 1, 1)),
                                    0, c.byref(desc), 0xAC3, None)
        readback = self.create_object(create_buffer, RESOURCE, device, c.byref(HeapProperties(3, 0, 0, 1, 1)),
                                      0, c.byref(desc), 0x400, None)
        create_queue = method(device, 8, HR, PTR, PTR, OUT)
        queue = self.create_object(create_queue, COMMAND_QUEUE, device, c.byref(QueueDesc(0, 0, 0, 1)))
        allocator = self.create_object(method(device, 9, HR, U32, PTR, OUT), COMMAND_ALLOCATOR, device, 0)
        create_list = method(device, 73, HR, PTR, PTR, PTR, PTR, OUT)
        commands = self.create_object(create_list, XBOX_GRAPHICS_LIST6, device, c.byref(ListDescX(0, 6, 1, 0)),
                                      allocator, None)
        fence = self.create_object(method(device, 36, HR, c.c_uint64, U32, PTR, OUT), FENCE, device, 0, 0)
        kernel = c.WinDLL("kernel32", use_last_error=True)
        create_event = bind(kernel, "CreateEventW", PTR, PTR, c.c_int, c.c_int, c.c_wchar_p)
        event = create_event(None, 0, 0, None)
        self.assertTrue(event, c.get_last_error())
        self.addCleanup(bind(kernel, "CloseHandle", c.c_int, PTR), event)
        wait_event = bind(kernel, "WaitForSingleObject", U32, PTR, U32)

        map_buffer = method(upload, 8, HR, U32, PTR, OUT)
        unmap_buffer = method(upload, 9, None, U32, PTR)
        copy = method(commands, 15, None, PTR, c.c_uint64, PTR, c.c_uint64, c.c_uint64)
        close = method(commands, 9, HR)
        reset_list = method(commands, 10, HR, PTR, PTR)
        reset_allocator = method(allocator, 8, HR)
        signal = method(queue, 16, HR, PTR, c.c_uint64)
        on_completion = method(fence, 9, HR, c.c_uint64, PTR)
        completed = method(fence, 8, c.c_uint64)
        execute = method(queue, 10, None, U32, PTR)
        execute_x = method(queue, 35, None, U32, PTR, c.c_uint64, U32)
        batch = (PTR * 1)(commands)
        empty, full = Range(0, 0), Range(0, COPY_BYTES)
        with self.assertRaises(OSError):
            execute(queue, 1, batch)
        with self.assertRaises(OSError):
            copy(commands, readback, 1, upload, 0, COPY_BYTES)

        for value, iteration in enumerate((0, 1, 2, 109), start=1):
            payload = array("I", (((word * 0x9E3779B9) & 0xFFFFFFFF) ^ iteration
                                  for word in range(COPY_BYTES // 4))).tobytes()
            mapped = PTR()
            self.assertEqual(map_buffer(upload, 0, c.byref(empty), c.byref(mapped)), 0)
            self.assertTrue(mapped.value)
            c.memmove(mapped, payload, COPY_BYTES)
            unmap_buffer(upload, 0, c.byref(full))
            if value > 1:
                self.assertEqual(reset_allocator(allocator), 0)
                self.assertEqual(reset_list(commands, allocator, None), 0)
            copy(commands, readback, 0, upload, 0, COPY_BYTES)
            if value == 1:
                method(commands, 132, None, U32, U32, c.c_uint64, c.c_uint64)(
                    commands, 0x700000, 0, 0, 0x0000FFFFFFFFFF00)
            self.assertEqual(close(commands), 0)
            if value % 2:
                execute(queue, 1, batch)
            else:
                execute_x(queue, 1, batch, 0, 0)
            self.assertEqual(signal(queue, fence, value), 0)
            if completed(fence) < value:
                self.assertEqual(on_completion(fence, value, event), 0)
                self.assertEqual(wait_event(event, 5000), 0)
            self.assertEqual(completed(fence), value)
            self.assertEqual(map_buffer(readback, 0, c.byref(full), c.byref(mapped)), 0)
            self.assertTrue(mapped.value)
            try:
                read = c.string_at(mapped, COPY_BYTES)
            finally:
                unmap_buffer(readback, 0, c.byref(empty))
            self.assertTrue(read == payload, f"GPU copy differs at fence {value}")
        self.assertEqual(sum(memoryview(read).cast("I")), 2251796361248768)
        self.assertEqual(method(device, 37, HR)(device), 0)

    def test_address_buffer_upload_observes_writes_and_remaps_at_submission(self):
        modules, create = exports(DIRECTORY)
        xmem, graphics = modules
        kernel = c.WinDLL("kernel32", use_last_error=True)
        device = make_device(create)
        self.addCleanup(method(device, 2, U32), device)
        configure = bind(graphics, "D3D12ConfigureVirtualMemoryX", HR, PTR)
        self.assertEqual(configure(c.byref(VirtualConfig(0, 4, 0))), 0)
        reserve = bind(xmem, "XMemVirtualAlloc", PTR, PTR, ADDRESS, U32, c.c_uint64, U32)
        allocate_pages = bind(xmem, "XMemAllocatePhysicalPages", c.c_int, c.c_uint64, PTR, PTR)
        free_pages = bind(xmem, "XMemFreePhysicalPages", c.c_int, ADDRESS, PTR)
        map_pages = bind(xmem, "XMemMapPhysicalPages", PTR, PTR, ADDRESS, PTR)
        release = bind(kernel, "VirtualFree", c.c_int, PTR, ADDRESS, U32)
        page, total, width = 1 << 16, 160 << 20, 128 << 20
        base = reserve(None, total, 0x42000, 7, 1)
        self.assertTrue(base, c.get_last_error())
        address = base + (32 << 20)
        backing = address + 3 * page

        def cleanup_memory():
            map_pages(base, 1, None)
            map_pages(backing, 2, None)
            release(base, total, 0x8001)
            self.assertTrue(release(base, 0, 0x8000), c.get_last_error())

        self.addCleanup(cleanup_memory)
        create_address = method(device, 133, HR, ADDRESS, PTR, c.c_int32, PTR, PTR, OUT)
        desc = AddressBufferDesc(1, 0, width, 1, 1, 1, 0, 1, 0, 1, 0x20004)
        self.assertEqual(c.sizeof(desc), 64)
        for invalid_address, initial, expected in (
            (address + page, -1, INVALID_ARGUMENT),
            (0, -1, INVALID_ARGUMENT),
            (address, 8, NOT_IMPLEMENTED),
        ):
            rejected = PTR(1)
            self.assertEqual(create_address(device, invalid_address, c.byref(desc), initial, None,
                                            guid(RESOURCE), c.byref(rejected)), expected)
            self.assertIsNone(rejected.value)
        source = self.create_object(create_address, RESOURCE, device, address, c.byref(desc), -1, None)
        self.assertEqual(method(source, 11, ADDRESS)(source), address)
        reported_desc = BufferDesc()
        method(source, 10, None, PTR)(source, c.byref(reported_desc))
        self.assertEqual((reported_desc.width, reported_desc.flags), (width, 0x20004))
        heap, flags = HeapProperties(), U32(123)
        self.assertEqual(method(source, 14, HR, PTR, PTR)(source, c.byref(heap), c.byref(flags)), 0)
        self.assertEqual((heap.kind, heap.creation_nodes, heap.visible_nodes, flags.value), (1, 1, 1, 0))

        count = ADDRESS(3)
        pages = (ADDRESS * 3)()
        self.assertTrue(allocate_pages(0, c.byref(count), pages), c.get_last_error())
        self.addCleanup(free_pages, 3, pages)
        create_buffer = method(device, 27, HR, PTR, U32, PTR, U32, PTR, PTR, OUT)
        length = 4096
        copied = BufferDesc(1, 0, length, 1, 1, 1, 0, 1, 0, 1, 0)
        readback = self.create_object(create_buffer, RESOURCE, device, c.byref(HeapProperties(3, 0, 0, 1, 1)),
                                      0, c.byref(copied), 0x400, None)
        queue = self.create_object(method(device, 8, HR, PTR, PTR, OUT), COMMAND_QUEUE,
                                   device, c.byref(QueueDesc(0, 0, 0, 1)))
        allocator = self.create_object(method(device, 9, HR, U32, PTR, OUT), COMMAND_ALLOCATOR, device, 0)
        commands = self.create_object(method(device, 73, HR, PTR, PTR, PTR, PTR, OUT), XBOX_GRAPHICS_LIST6,
                                      device, c.byref(ListDescX(0, 6, 1, 0)), allocator, None)
        fence = self.create_object(method(device, 36, HR, c.c_uint64, U32, PTR, OUT), FENCE, device, 0, 0)
        event = bind(kernel, "CreateEventW", PTR, PTR, c.c_int, c.c_int, c.c_wchar_p)(None, 0, 0, None)
        self.assertTrue(event, c.get_last_error())
        self.addCleanup(bind(kernel, "CloseHandle", c.c_int, PTR), event)
        wait_event = bind(kernel, "WaitForSingleObject", U32, PTR, U32)
        source_offset = backing - address + page - length // 2
        method(commands, 15, None, PTR, c.c_uint64, PTR, c.c_uint64, c.c_uint64)(
            commands, readback, 0, source, source_offset, length)
        self.assertEqual(method(commands, 9, HR)(commands), 0)
        execute = method(queue, 10, None, U32, PTR)
        batch = (PTR * 1)(commands)
        with self.assertRaises(OSError):
            execute(queue, 1, batch)

        self.assertEqual(map_pages(backing, 2, pages), backing)
        self.assertEqual(map_pages(base, 1, pages), base)
        needed = Range(source_offset, source_offset + length)
        mapped = PTR()
        self.assertEqual(method(source, 8, HR, U32, PTR, OUT)(source, 0, c.byref(needed), c.byref(mapped)), 0)
        self.assertEqual(mapped.value, address)
        method(source, 9, None, U32, PTR)(source, 0, None)
        for turn, second in enumerate((0x65, 0xC2), 1):
            first = (b"\x2c", b"\x51")[turn - 1]
            c.memmove(base + page - length // 2, first * (length // 2), length // 2)
            if turn == 2:
                self.assertEqual(map_pages(backing + page, 1, (ADDRESS * 1)(pages[2])), backing + page)
            c.memset(backing + page, second, length // 2)

            execute(queue, 1, batch)
            self.assertEqual(method(queue, 16, HR, PTR, c.c_uint64)(queue, fence, turn), 0)
            self.assertEqual(method(fence, 9, HR, c.c_uint64, PTR)(fence, turn, event), 0)
            self.assertEqual(wait_event(event, 5000), 0)
            full = Range(0, length)
            dr = PTR()
            self.assertEqual(method(readback, 8, HR, U32, PTR, OUT)(readback, 0, c.byref(full), c.byref(dr)), 0)
            actual = c.string_at(dr, length)
            method(readback, 9, None, U32, PTR)(readback, 0, c.byref(Range(0, 0)))
            self.assertEqual(actual, first * (length // 2) + bytes([second]) * (length // 2))
        self.assertEqual(method(device, 37, HR)(device), 0)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("directory", type=Path)
    DIRECTORY = parser.parse_args().directory.resolve(strict=True)
    unittest.main(argv=[__file__], verbosity=2)
