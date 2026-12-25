import argparse
import ctypes as c
from pathlib import Path
import struct
import unittest

from check_abi import HR, INVALID_ARGUMENT, NO_INTERFACE, OK, OUT, PTR, U32, U64, VirtualConfig, bind
from check_device import E_POINTER, IUNKNOWN, UNSUPPORTED_SLOT, XBOX_DEVICE11, exports, guid, make_device, method


DIRECTORY = None
HEAP_IID = "8efb471d-616c-4f49-90f7-127bb763fa51"
STRIDES = (32, 16, 128, 128)
ADDRESS = c.c_size_t


class HeapDesc(c.Structure):
    _fields_ = [("kind", U32), ("count", U32), ("flags", U32), ("nodes", U32)]


class PlacedHeap(c.Structure):
    _fields_ = [("desc", HeapDesc), ("address", ADDRESS), ("size", ADDRESS)]


class DescriptorCheck(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.modules, cls.create = exports(DIRECTORY)
        configure = bind(cls.modules[1], "D3D12ConfigureVirtualMemoryX", HR, PTR)
        if configure(c.byref(VirtualConfig(0, 4, 0))) != OK:
            raise RuntimeError("D3D12 did not configure the graphics address space")

    def own(self, obj):
        self.addCleanup(method(obj, 2, U32), obj)
        return obj

    def create_heap(self, device, desc):
        obj = PTR()
        create = method(device, 14, HR, PTR, PTR, OUT)
        self.assertEqual(create(device, c.byref(desc), guid(HEAP_IID), c.byref(obj)), OK)
        self.assertTrue(obj.value)
        return obj

    def assert_diagnostic(self, call, *args):
        with self.assertRaises(OSError) as diagnostic:
            call(*args)
        self.assertEqual(diagnostic.exception.winerror & 0xFFFFFFFF, UNSUPPORTED_SLOT)

    def test_strides_handles_and_com_lifetime(self):
        device = make_device(self.create)
        self.addCleanup(lambda: method(device, 2, U32)(device) if device.value else None)
        increment = method(device, 15, U32, U32)
        self.assertEqual([increment(device, kind) for kind in range(5)], [*STRIDES, 0])
        self.assertEqual(increment(device, 0xFFFFFFFF), 0)
        for kind, step in enumerate(STRIDES):
            desc = PlacedHeap(HeapDesc(kind, 3, int(kind < 2), 1), 0, 0)
            heap = self.own(self.create_heap(device, desc))
            found = HeapDesc()
            method(heap, 8, None, PTR)(heap, c.byref(found))
            self.assertEqual(bytes(found), bytes(desc.desc))
            cpu = method(heap, 9, ADDRESS)(heap)
            self.assertEqual(method(heap, 10, ADDRESS)(heap), cpu)
            self.assertEqual(cpu % 64, 0)
            self.assertEqual(c.string_at(cpu, 3 * step), bytes(3 * step))

        identity = PTR()
        self.assertEqual(method(heap, 0, HR, PTR, OUT)(heap, guid(IUNKNOWN), c.byref(identity)), OK)
        self.assertEqual(identity.value, heap.value)
        self.assertEqual(method(heap, 2, U32)(identity), 1)
        expected = device.value
        self.assertEqual(method(device, 2, U32)(device), 4)
        device.value = None
        parent = PTR()
        self.assertEqual(method(heap, 7, HR, PTR, OUT)(heap, guid(XBOX_DEVICE11), c.byref(parent)), OK)
        self.assertEqual(parent.value, expected)
        self.assertEqual(method(parent, 2, U32)(parent), 4)

    def test_placed_heap_preserves_caller_storage_and_releases_registration(self):
        device = self.own(make_device(self.create))
        storage = (c.c_uint64 * 8)(1, 2, 3, 4, 5, 6, 7, 8)
        desc = PlacedHeap(HeapDesc(1, 4, 0, 0), c.addressof(storage), c.sizeof(storage))
        heap = self.create_heap(device, desc)
        create = method(device, 14, HR, PTR, PTR, OUT)
        try:
            address = method(heap, 9, ADDRESS)(heap)
            self.assertEqual(address, c.addressof(storage))
            self.assertEqual(list(storage), list(range(1, 9)))
            duplicate = PTR(1)
            self.assertEqual(create(device, c.byref(desc), guid(HEAP_IID), c.byref(duplicate)), INVALID_ARGUMENT)
            self.assertIsNone(duplicate.value)
            method(device, 24, None, U32, ADDRESS, ADDRESS, U32)(device, 2, address + 16, address, 1)
            self.assertEqual(list(storage), [1, 2, 1, 2, 3, 4, 7, 8])
        finally:
            self.assertEqual(method(heap, 2, U32)(heap), 0)
        again = self.own(self.create_heap(device, desc))
        self.assertEqual(method(again, 9, ADDRESS)(again), c.addressof(storage))
        self.assertEqual(list(storage), [1, 2, 1, 2, 3, 4, 7, 8])

    def test_plain_descriptor_at_page_end_can_create_a_heap(self):
        device = self.own(make_device(self.create))
        kernel = c.WinDLL("kernel32", use_last_error=True)
        alloc = bind(kernel, "VirtualAlloc", PTR, PTR, ADDRESS, U32, U32)
        protect = bind(kernel, "VirtualProtect", c.c_int, PTR, ADDRESS, U32, PTR)
        free = bind(kernel, "VirtualFree", c.c_int, PTR, ADDRESS, U32)
        pages = alloc(None, 8192, 0x3000, 4)
        self.assertTrue(pages, c.get_last_error())
        self.addCleanup(free, pages, 0, 0x8000)
        old = U32()
        self.assertTrue(protect(pages + 4096, 4096, 1, c.byref(old)))
        desc = HeapDesc.from_address(pages + 4096 - c.sizeof(HeapDesc))
        desc.kind, desc.count = 2, 2
        heap = self.own(self.create_heap(device, desc))
        self.assertNotEqual(method(heap, 9, ADDRESS)(heap), pages + 4096)

    def test_invalid_requests_leave_the_output_null(self):
        device = self.own(make_device(self.create))
        create = method(device, 14, HR, PTR, PTR, OUT)
        good = PlacedHeap(HeapDesc(0, 4, 0, 0), 0, 0)
        self.assertEqual(create(device, c.byref(good), guid(HEAP_IID), None), E_POINTER)
        for desc, iid, expected in (
            (None, HEAP_IID, INVALID_ARGUMENT),
            (good, XBOX_DEVICE11, NO_INTERFACE),
            (PlacedHeap(HeapDesc(4, 4, 0, 0), 0, 0), HEAP_IID, INVALID_ARGUMENT),
            (PlacedHeap(HeapDesc(2, 4, 1, 0), 0, 0), HEAP_IID, INVALID_ARGUMENT),
            (PlacedHeap(HeapDesc(0, 4, 0, 2), 0, 0), HEAP_IID, INVALID_ARGUMENT),
            (PlacedHeap(HeapDesc(0, 4, 0, 0), 0x10000, 128), HEAP_IID, INVALID_ARGUMENT),
        ):
            out = PTR(1)
            self.assertEqual(create(device, c.byref(desc) if desc else None, guid(iid), c.byref(out)), expected)
            self.assertIsNone(out.value)

    def test_low_placeholder_can_back_a_placed_descriptor_heap(self):
        xmem = self.modules[0]
        allocate = bind(xmem, "XMemVirtualAlloc", PTR, PTR, ADDRESS, U32, U64, U32)
        query = bind(xmem, "XMemVirtualQuery", c.c_int, PTR, PTR, PTR)
        allocate_pages = bind(xmem, "XMemAllocatePhysicalPages", c.c_int, U64, PTR, PTR)
        free_pages = bind(xmem, "XMemFreePhysicalPages", c.c_int, ADDRESS, PTR)
        map_pages = bind(xmem, "XMemMapPhysicalPages", PTR, PTR, ADDRESS, PTR)
        kernel = c.WinDLL("kernel32", use_last_error=True)
        free = bind(kernel, "VirtualFree", c.c_int, PTR, ADDRESS, U32)
        device = self.own(make_device(self.create))
        total, segment = 128 << 20, 1 << 16
        base = allocate(None, total, 0x42000, 7, 1)
        self.assertTrue(base, c.get_last_error())
        def release_reservation():
            free(base, total, 0x8001)
            self.assertTrue(free(base, 0, 0x8000))

        self.addCleanup(release_reservation)
        self.assertEqual(base % segment, 0)
        self.assertLessEqual(base + total, 1 << 32)
        for address in (base, base + total - 1):
            info = c.create_string_buffer(64)
            self.assertEqual(query(PTR(-1), address, info), 1)
            self.assertEqual(struct.unpack_from("<Q", info, 8)[0], base)
            self.assertEqual(struct.unpack_from("<I", info, 32)[0], 0x2000)
        self.assertEqual(allocate(base, 8 << 20, 0x20406000, 0x27, 0x1004), base)
        self.assertIsNone(allocate(base + total, segment, 0x20406000, 0x27, 0x1004))
        count = ADDRESS(1)
        pages = (ADDRESS * 1)()
        self.assertTrue(allocate_pages(0, c.byref(count), pages), c.get_last_error())
        self.addCleanup(free_pages, 1, pages)
        self.assertEqual(map_pages(base, 1, pages), base, c.get_last_error())
        self.addCleanup(map_pages, base, 1, None)
        desc = PlacedHeap(HeapDesc(0, segment // 32, 1, 0), base, segment)
        heap = self.own(self.create_heap(device, desc))
        address = method(heap, 9, ADDRESS)(heap)
        self.assertEqual(address, base)
        c.memmove(address, b"\x7f" * 32, 32)
        method(device, 24, None, U32, ADDRESS, ADDRESS, U32)(device, 1, address + 32, address, 0)
        self.assertEqual(c.string_at(address + 32, 32), b"\x7f" * 32)

    def test_scatter_remaps_one_page_and_preserves_surrounding_data_and_aliases(self):
        xmem = self.modules[0]
        allocate = bind(xmem, "XMemVirtualAlloc", PTR, PTR, ADDRESS, U32, U64, U32)
        allocate_pages = bind(xmem, "XMemAllocatePhysicalPages", c.c_int, U64, PTR, PTR)
        free_pages = bind(xmem, "XMemFreePhysicalPages", c.c_int, ADDRESS, PTR)
        map_pages = bind(xmem, "XMemMapPhysicalPages", PTR, PTR, ADDRESS, PTR)
        scatter = bind(xmem, "XMemMapPhysicalPagesScatter", c.c_int, PTR, ADDRESS, PTR)
        kernel = c.WinDLL("kernel32", use_last_error=True)
        free = bind(kernel, "VirtualFree", c.c_int, PTR, ADDRESS, U32)
        page = 1 << 16
        base = allocate(None, 4 * page, 0x42000, 7, 1)
        self.assertTrue(base, c.get_last_error())
        count = ADDRESS(4)
        pages = (ADDRESS * 4)()
        try:
            self.assertTrue(allocate_pages(0, c.byref(count), pages), c.get_last_error())
            self.assertEqual(map_pages(base, 4, pages), base, c.get_last_error())
            for index in range(4):
                c.memset(base + index * page, index + 10, page)
            address = (ADDRESS * 1)(base + page)
            third_page = (ADDRESS * 1)(pages[2])
            self.assertTrue(scatter(address, 1, third_page), c.get_last_error())
            self.assertEqual([c.string_at(base + n * page, 1)[0] for n in range(4)], [10, 12, 12, 13])
            c.memset(base + page + 256, 91, 1)
            self.assertEqual(c.string_at(base + 2 * page + 256, 1)[0], 91)

            wrong = (ADDRESS * 2)(pages[0], 1)
            self.assertFalse(scatter((ADDRESS * 2)(base + page, base + 2 * page), 2, wrong))
            self.assertEqual(c.string_at(base + page + 256, 1)[0], 91)
            self.assertEqual(map_pages(base, 4, pages), base, c.get_last_error())
            self.assertEqual([c.string_at(base + n * page, 1)[0] for n in range(4)], [10, 11, 12, 13])

            self.assertTrue(free_pages(4, pages))
            self.assertEqual(c.string_at(base + 2 * page + 256, 1)[0], 91)
            self.assertIsNone(map_pages(base + page, 1, third_page))
            self.assertTrue(scatter(address, 1, (ADDRESS * 1)(0)), c.get_last_error())
            self.assertEqual(c.string_at(base + 2 * page + 256, 1)[0], 91)
        finally:
            self.assertEqual(map_pages(base, 4, None), base, c.get_last_error())
            free_pages(4, pages)
            free(base, 4 * page, 0x8001)
            self.assertTrue(free(base, 0, 0x8000), c.get_last_error())

    def test_failed_native_map_rolls_back_the_previous_view(self):
        xmem = self.modules[0]
        allocate = bind(xmem, "XMemVirtualAlloc", PTR, PTR, ADDRESS, U32, U64, U32)
        allocate_pages = bind(xmem, "XMemAllocatePhysicalPages", c.c_int, U64, PTR, PTR)
        free_pages = bind(xmem, "XMemFreePhysicalPages", c.c_int, ADDRESS, PTR)
        map_pages = bind(xmem, "XMemMapPhysicalPages", PTR, PTR, ADDRESS, PTR)
        kernel = c.WinDLL("kernelbase", use_last_error=True)
        alloc2 = bind(kernel, "VirtualAlloc2", PTR, PTR, PTR, ADDRESS, U32, U32, PTR, U32)
        free = bind(kernel, "VirtualFree", c.c_int, PTR, ADDRESS, U32)
        page = 1 << 16
        base = allocate(None, 2 * page, 0x42000, 7, 1)
        self.assertTrue(base, c.get_last_error())
        pages = (ADDRESS * 3)()
        count = ADDRESS(3)
        external = False
        try:
            self.assertTrue(allocate_pages(0, c.byref(count), pages), c.get_last_error())
            self.assertEqual(map_pages(base, 1, pages), base, c.get_last_error())
            c.memset(base, 123, 1)
            external = alloc2(None, base + page, page, 0x7000, 4, None, 0) == base + page
            self.assertTrue(external)
            c.memset(base + page, 55, 1)
            self.assertIsNone(map_pages(base, 2, (ADDRESS * 2)(pages[2], pages[0])))
            self.assertEqual(c.string_at(base, 1)[0], 123)
            self.assertEqual(c.string_at(base + page, 1)[0], 55)
        finally:
            self.assertEqual(map_pages(base, 1 if external else 2, None), base, c.get_last_error())
            free_pages(3, pages)
            if external:
                self.assertTrue(free(base + page, 0, 0x8000), c.get_last_error())
            else:
                free(base, 2 * page, 0x8001)
            self.assertTrue(free(base, 0, 0x8000), c.get_last_error())

    def test_copy_ranges_preserves_bytes_and_checks_all_destinations_before_writing(self):
        device = self.own(make_device(self.create))
        other = self.own(make_device(self.create))
        copy = method(device, 23, None, U32, PTR, PTR, U32, PTR, PTR, U32)
        simple = method(device, 24, None, U32, ADDRESS, ADDRESS, U32)
        for kind, step in enumerate(STRIDES):
            with self.subTest(kind=kind):
                desc = PlacedHeap(HeapDesc(kind, 6, 0, 0), 0, 0)
                heaps = (self.own(self.create_heap(owner, desc)) for owner in (device, device, other))
                source, destination, foreign = [method(heap, 9, ADDRESS)(heap) for heap in heaps]
                contents = b"".join(bytes([n]) * step for n in range(1, 7))
                c.memmove(source, contents, len(contents))
                src = (ADDRESS * 2)(source + 2 * step, source)
                dst = (ADDRESS * 3)(destination, destination + 2 * step, destination + 5 * step)
                sizes = (U32 * 2)(2, 1)
                copy(device, 3, dst, None, 2, src, sizes, kind)
                self.assertEqual(c.string_at(destination, 6 * step), bytes([3]) * step
                                 + bytes(step) + bytes([4]) * step + bytes(2 * step) + bytes([1]) * step)
                before = c.string_at(destination, 6 * step)
                dst[2] = foreign
                self.assert_diagnostic(copy, device, 3, dst, None, 2, src, sizes, kind)
                self.assertEqual(c.string_at(destination, 6 * step), before)
                self.assert_diagnostic(simple, device, 1, destination + 1, source, kind)
                self.assert_diagnostic(simple, device, 2, destination + 5 * step, source, kind)
                c.memmove(destination, contents, len(contents))
                simple(device, 5, destination + step, destination, kind)
                self.assertEqual(c.string_at(destination, 6 * step), contents[:step] + contents[:5 * step])


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("directory", type=Path)
    DIRECTORY = parser.parse_args().directory.resolve(strict=True)
    unittest.main(argv=[__file__], verbosity=2)
