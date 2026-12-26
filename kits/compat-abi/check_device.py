import argparse
from concurrent.futures import ThreadPoolExecutor
import ctypes as c
from pathlib import Path
import subprocess
import sys
from threading import Barrier, Event
from time import sleep
import unittest
import uuid

from check_abi import HR, INVALID_ARGUMENT, NO_INTERFACE, NOT_IMPLEMENTED, OK, OUT, PTR, TextureDesc, U32, U64, bind
from check_xmem import MEM_PLACEHOLDER, PAGE_BYTES, PAGE_NOACCESS, release_placeholder
from check_xg import LayoutOut


DIRECTORY = None
VERSION = 0x00020004
XBOX_DEVICE11 = "5405c344-d457-444e-b4dd-2366e45aee39"
XBOX_DEVICE = "189819f1-1db6-4b57-be54-1821339b85f7"
IUNKNOWN = "00000000-0000-0000-c000-000000000046"
COMMAND_QUEUE = "0ec870a6-5d7e-4c22-8cfc-5baae07616ed"
COMMAND_ALLOCATOR = "6102dee4-af59-4b09-b999-b44d73f09b24"
XBOX_GRAPHICS_LIST6 = "c3827890-4024-474c-98cf-645b51dc4874"
FENCE = "0a753dcf-c4d8-4b91-adf6-be5a60d95a76"
DEVICE_CHILD = "905db94b-a00c-4140-9df5-2b64ca9ea357"
E_POINTER = -2147467261
UNSUPPORTED_SLOT = 0xE0535801


def guid(text):
    return c.create_string_buffer(uuid.UUID(text).bytes_le)


def exports(directory):
    xmem = c.WinDLL(str(directory / "xmem.dll"))
    d3d12 = c.WinDLL(str(directory / "d3d12_xs.dll"))
    return (xmem, d3d12), bind(d3d12, "D3D12XboxCreateDevice", HR, PTR, c.POINTER(U32), PTR, OUT)


def method(device, slot, result, *arguments):
    table = c.cast(device, c.POINTER(c.POINTER(PTR))).contents
    return c.WINFUNCTYPE(result, PTR, *arguments)(table[slot])


def make_device(create):
    out = PTR()
    result = create(None, c.byref(U32(VERSION)), guid(XBOX_DEVICE11), c.byref(out))
    if result != OK or not out.value:
        raise RuntimeError(f"unable to create the Xbox device ({result & 0xFFFFFFFF:#010x})")
    return out


class Luid(c.Structure):
    _fields_ = [("low", U32), ("high", c.c_int32)]


class FeatureLevels(c.Structure):
    _fields_ = [("count", U32), ("levels", c.POINTER(U32)), ("highest", U32)]


class HeapProperties(c.Structure):
    _fields_ = [("kind", U32), ("cpu_pages", U32), ("pool", U32),
                ("creation_nodes", U32), ("visible_nodes", U32)]


class AllocationInfo(c.Structure):
    _fields_ = [("size", U64), ("alignment", U64)]


class AllocationDesc(c.Structure):
    _fields_ = TextureDesc._fields_ + [("feedback", U32 * 3)]


class AllocationPlacement(c.Structure):
    _fields_ = [("offset", U64), ("alignment", U64), ("size", U64)]


class QueueDesc(c.Structure):
    _fields_ = [("kind", U32), ("priority", c.c_int32), ("flags", U32), ("nodes", U32)]


class QueueDescX(c.Structure):
    _fields_ = [("kind", U32), ("flags", U32), ("engine", U32), ("queue", U32)]


class ListDescX(c.Structure):
    _fields_ = [("kind", U32), ("flags", U32), ("nodes", U32), ("barrier_batch", U32)]


class XboxDeviceCheck(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.modules, cls.create = exports(DIRECTORY)

    def own(self, obj):
        self.addCleanup(method(obj, 2, U32), obj)
        return obj

    def test_optional_pipeline_queries_allow_guest_fallback(self):
        device = self.own(make_device(self.create))
        for slot in (57, 67):
            with self.subTest(slot=slot):
                query = method(device, slot, HR, PTR, PTR, OUT)
                out = PTR(1)
                self.assertEqual(query(device, None, None, c.byref(out)), NOT_IMPLEMENTED)
                self.assertIsNone(out.value)
                self.assertEqual(query(device, None, None, None), NOT_IMPLEMENTED)

    def test_graphics_page_pool_requires_contiguous_mapped_backing(self):
        xmem = self.modules[0]
        count_ptr = c.POINTER(c.c_size_t)
        configure = bind(xmem, "SxngConfigureGraphicsAddressSpace", HR, c.POINTER(U64), c.POINTER(U64))
        reserve = bind(xmem, "XMemVirtualAlloc", PTR, PTR, c.c_size_t, U32, U64, U32)
        allocate = bind(xmem, "XMemAllocatePhysicalPages", c.c_int32, U64, count_ptr, count_ptr)
        free = bind(xmem, "XMemFreePhysicalPages", c.c_int32, c.c_size_t, count_ptr)
        map_pages = bind(xmem, "XMemMapPhysicalPages", PTR, PTR, c.c_size_t, count_ptr)
        self.assertEqual(configure(c.byref(U64()), c.byref(U64())), OK)
        address = reserve(None, 3 * PAGE_BYTES, MEM_PLACEHOLDER, 7, PAGE_NOACCESS)
        self.assertTrue(address)
        self.addCleanup(release_placeholder, address, 3)
        frames = (c.c_size_t * 3)()
        self.assertTrue(allocate(0, c.byref(c.c_size_t(3)), frames))
        self.addCleanup(free, 3, frames)
        self.addCleanup(map_pages, address, 3, None)

        device = self.own(make_device(self.create))
        other = self.own(make_device(self.create))
        register = method(device, 74, HR, U64, U32, c.POINTER(U64))
        unregister = method(device, 75, None, U64)
        untouched = 0xA7A7A7A7A7A7A7A7
        token = U64(untouched)
        self.assertEqual(register(device, address, 1, None), E_POINTER)
        self.assertEqual(register(device, address, 3, c.byref(token)), INVALID_ARGUMENT)
        self.assertEqual(token.value, untouched)
        self.assertEqual(map_pages(address, 3, frames), address)

        for invalid_address, invalid_count in (
                (address + 1, 1), (address, 0), (address, 4), (0xFFFFFFFFFFFF0000, 1)):
            self.assertEqual(register(device, invalid_address, invalid_count, c.byref(token)), INVALID_ARGUMENT)
            self.assertEqual(token.value, untouched)
        self.assertEqual(register(device, address, 3, c.byref(token)), OK)
        self.assertGreater(token.value, 0)
        self.assertLess(token.value, 1 << 32)
        self.addCleanup(unregister, device, token.value)
        other_token = U64()
        self.assertEqual(register(other, address, 3, c.byref(other_token)), OK)
        self.assertNotEqual(other_token.value, token.value)
        self.addCleanup(unregister, other, other_token.value)
        unregister(other, token.value)
        unregister(device, token.value)
        unregister(device, token.value)

        self.assertEqual(map_pages(address + PAGE_BYTES, 1, None), address + PAGE_BYTES)
        self.assertEqual(register(device, address, 3, c.byref(token)), INVALID_ARGUMENT)
        self.assertEqual(register(device, address + 2 * PAGE_BYTES, 1, c.byref(token)), OK)
        self.assertNotEqual(token.value, other_token.value)
        self.addCleanup(unregister, device, token.value)

    def fence(self, device, initial, flags=0):
        obj = PTR()
        create = method(device, 36, HR, c.c_uint64, U32, PTR, OUT)
        self.assertEqual(create(device, initial, flags, guid(FENCE), c.byref(obj)), OK)
        self.assertTrue(obj.value)
        return self.own(obj)

    def command_allocator(self, device, kind=0):
        obj = PTR()
        create = method(device, 9, HR, U32, PTR, OUT)
        self.assertEqual(create(device, kind, guid(COMMAND_ALLOCATOR), c.byref(obj)), OK)
        self.assertTrue(obj.value)
        return self.own(obj)

    def command_list_x(self, device, allocator, kind=0):
        create = method(device, 73, HR, PTR, PTR, PTR, PTR, OUT)
        obj = PTR()
        desc = ListDescX(kind, 2, 1, 0)
        self.assertEqual(create(device, c.byref(desc), allocator, None, guid(XBOX_GRAPHICS_LIST6), c.byref(obj)), OK)
        self.assertTrue(obj.value)
        return self.own(obj)

    def test_validate_version_interface_and_probe_creation(self):
        out = PTR(1)
        version = U32(VERSION)
        self.assertEqual(self.create(None, None, guid(XBOX_DEVICE11), c.byref(out)), INVALID_ARGUMENT)
        self.assertIsNone(out.value)
        out.value = 1
        self.assertEqual(self.create(None, c.byref(version), guid(IUNKNOWN), c.byref(out)), NO_INTERFACE)
        self.assertIsNone(out.value)
        version.value = VERSION + 1
        self.assertEqual(self.create(None, c.byref(version), guid(XBOX_DEVICE11), c.byref(out)), NOT_IMPLEMENTED)
        self.assertIsNone(out.value)
        version.value = VERSION
        self.assertEqual(self.create(None, c.byref(version), guid(XBOX_DEVICE11), None), 1)

    def test_xbox_layout_and_com_identity(self):
        device = make_device(self.create)
        release = method(device, 2, U32)
        try:
            self.assertEqual(c.c_uint64.from_address(device.value + 0x10).value, 0)
            self.assertEqual(U32.from_address(device.value + 0x18).value, 1)
            query = method(device, 0, HR, PTR, OUT)
            for name in (IUNKNOWN, XBOX_DEVICE, XBOX_DEVICE11):
                with self.subTest(iid=name):
                    out = PTR()
                    self.assertEqual(query(device, guid(name), c.byref(out)), OK)
                    self.assertEqual(out.value, device.value)
                    self.assertEqual(release(out), 1)
            out = PTR(1)
            self.assertEqual(query(device, guid("657800a5-7750-4889-a0db-1ddc2ea4a406"), c.byref(out)), NO_INTERFACE)
            self.assertIsNone(out.value)
        finally:
            self.assertEqual(release(device), 0)

    def test_real_host_features_and_independent_lifetime(self):
        first = make_device(self.create)
        try:
            second = make_device(self.create)
        finally:
            self.assertEqual(method(first, 2, U32)(first), 0)
        try:
            self.assertEqual(method(second, 7, U32)(second), 1)
            self.assertEqual(method(second, 37, HR)(second), OK)
            luid = method(second, 43, Luid)(second)
            self.assertTrue(luid.low or luid.high)
            features = method(second, 13, HR, c.c_int32, PTR, U32)
            values = (U32 * 2)(0xB000, 0xC000)
            request = FeatureLevels(len(values), values, 0)
            self.assertEqual(features(second, 2, c.byref(request), c.sizeof(request)), OK)
            self.assertEqual(request.highest, 0xC000)
            request.count = 0
            self.assertEqual(features(second, 2, c.byref(request), c.sizeof(request)), INVALID_ARGUMENT)
            options = (U32 * 16)(*[0xFFFFFFFF] * 16)
            self.assertEqual(features(second, 0, options, 60), INVALID_ARGUMENT)
            self.assertTrue(all(word == 0xFFFFFFFF for word in options))
            self.assertEqual(features(second, 0, options, c.sizeof(options)), OK)
            self.assertEqual(options[11], 0)
            rgba = (U32 * 3)(28, 0, 0)
            self.assertEqual(features(second, 3, rgba, c.sizeof(rgba)), OK)
            self.assertNotEqual(rgba[1], 0)
        finally:
            self.assertEqual(method(second, 2, U32)(second), 0)

    def test_custom_heap_properties_follow_the_reported_architecture(self):
        device = make_device(self.create)
        try:
            features = method(device, 13, HR, c.c_int32, PTR, U32)
            architecture = (U32 * 4)(0, 0, 0, 0)
            self.assertEqual(features(device, 1, architecture, c.sizeof(architecture)), OK)
            _, _, uma, coherent = architecture
            heap_properties = method(device, 26, PTR, PTR, U32, U32)
            self.assertEqual(c.sizeof(HeapProperties), 20)
            self.assertIsNone(heap_properties(None, device, 0, 1))
            for kind, cpu_pages, pool in ((1, 1, 1 if uma else 2),
                                          (2, 3 if coherent else 2, 1), (3, 3, 1), (4, 0, 0)):
                for mask in (0, 1):
                    with self.subTest(kind=kind, mask=mask):
                        guarded = (U32 * 7)(0xDEADBEEF, 0, 0, 0, 0, 0, 0xDEADBEEF)
                        out = c.byref(guarded, c.sizeof(U32))
                        self.assertEqual(heap_properties(out, device, mask, kind), c.cast(out, PTR).value)
                        self.assertEqual(list(guarded), [0xDEADBEEF, 4, cpu_pages, pool, 1, 1, 0xDEADBEEF])
            rejected = HeapProperties()
            heap_properties(c.byref(rejected), device, 2, 1)
            self.assertEqual((rejected.kind, rejected.cpu_pages, rejected.pool,
                              rejected.creation_nodes, rejected.visible_nodes), (4, 0, 0, 0, 0))
        finally:
            self.assertEqual(method(device, 2, U32)(device), 0)

    def test_resource_allocation_uses_xg_layout_and_ordered_alignment(self):
        device = self.own(make_device(self.create))
        query = method(device, 25, PTR, PTR, U32, U32, PTR)
        xg = c.WinDLL(str(DIRECTORY / "xg_xs.dll"))
        create = bind(xg, "XGCreateTextureComputer", HR, c.POINTER(TextureDesc), OUT)
        first = TextureDesc(1, 0, 65, 1, 1, 1, 0, 1, 0, 1, 0)
        last = TextureDesc(1, 1 << 22, 111, 1, 1, 1, 0, 1, 0, 1, 0)
        self.assertEqual(c.sizeof(TextureDesc), 56)
        self.assertEqual(c.sizeof(AllocationInfo), 16)
        for layout, flags in ((0, 0x100005), (0x105, 0)):
            with self.subTest(layout=layout, flags=flags):
                texture = TextureDesc(3, 0, 1600, 900, 1, 1, 28, 1, 0, layout, flags)
                xg_input = TextureDesc.from_buffer_copy(texture)
                xg_input.flags &= 3
                computer = PTR()
                self.assertEqual(create(c.byref(xg_input), c.byref(computer)), OK)
                try:
                    native = LayoutOut()
                    self.assertEqual(method(computer, 2, HR, PTR)(computer, c.byref(native)), OK)
                finally:
                    method(computer, 1, U32)(computer)
                self.assertGreater(native.size, 0)
                placed_size = (native.size + native.alignment - 1) & -native.alignment
                single = AllocationInfo()
                self.assertEqual(query(c.byref(single), device, 1, 1, c.byref(texture)), c.addressof(single))
                self.assertEqual((single.size, single.alignment), (placed_size, max(native.alignment, 65536)))
                items = (TextureDesc * 3)(first, texture, last)
                unaligned = c.create_string_buffer(c.sizeof(items) + 1)
                c.memmove(c.addressof(unaligned) + 1, items, c.sizeof(items))
                guarded = (U64 * 4)(0xA9, 0, 0, 0xB7)
                result = c.byref(guarded, 8)
                self.assertEqual(query(result, device, 0, 3, c.byref(unaligned, 1)), c.cast(result, PTR).value)
                texture_start = (65536 + native.alignment - 1) & -native.alignment
                last_start = (texture_start + placed_size + (1 << 22) - 1) & -(1 << 22)
                self.assertEqual(list(guarded), [0xA9, last_start + 65536, 1 << 22, 0xB7])

    def test_resource_allocation_preserves_explicit_small_texture_alignment(self):
        device = self.own(make_device(self.create))
        query = method(device, 25, PTR, PTR, U32, U32, PTR)
        query_extended = method(device, 108, PTR, PTR, U32, U32, PTR, PTR)
        small = TextureDesc(3, 4096, 128, 72, 1, 7, 41, 1, 0, 0x100, 0x300000)
        buffer = TextureDesc(1, 0, 65, 1, 1, 1, 0, 1, 0, 1, 0)
        result = AllocationInfo()
        query(c.byref(result), device, 0, 1, c.byref(small))
        self.assertEqual((result.size, result.alignment), (0xE000, 4096))
        mixed = (TextureDesc * 2)(small, buffer)
        query(c.byref(result), device, 0, 2, mixed)
        self.assertEqual((result.size, result.alignment), (131072, 65536))
        extended = (AllocationDesc * 2)()
        for item in extended:
            c.memmove(c.byref(item), c.byref(small), c.sizeof(small))
        details = (AllocationPlacement * 2)()
        query_extended(c.byref(result), device, 0, 2, extended, details)
        self.assertEqual((result.size, result.alignment), (0x1C000, 4096))
        self.assertEqual([(item.offset, item.alignment, item.size) for item in details],
                         [(0, 4096, 0xE000), (0xE000, 4096, 0xE000)])

    def test_resource_allocation_accounts_for_multisampled_color_and_depth(self):
        device = self.own(make_device(self.create))
        query = method(device, 25, PTR, PTR, U32, U32, PTR)
        out = AllocationInfo()
        small = TextureDesc(3, 0, 1, 1, 1, 1, 28, 4, 0, 0, 1)
        query(c.byref(out), device, 1, 1, c.byref(small))
        self.assertEqual((out.size, out.alignment), (65536, 65536))
        for texture_format, flags, bytes_per_pixel in ((28, 1, 4), (45, 2, 5)):
            for samples in (2, 4, 8):
                with self.subTest(format=texture_format, samples=samples):
                    texture = TextureDesc(3, 0, 1024, 1024, 1, 1, texture_format, samples, 0, 0, flags)
                    query(c.byref(out), device, 1, 1, c.byref(texture))
                    self.assertEqual((out.size, out.alignment),
                                     (1024 * 1024 * samples * bytes_per_pixel, 65536))
        for field, value in (("samples", 3), ("mips", 2), ("quality", 1), ("dimension", 4)):
            with self.subTest(field=field):
                texture = TextureDesc(3, 0, 64, 64, 1, 1, 28, 4, 0, 0, 1)
                setattr(texture, field, value)
                query(c.byref(out), device, 1, 1, c.byref(texture))
                self.assertEqual((out.size, out.alignment), ((1 << 64) - 1, 0))

    def test_extended_allocation_reports_all_offsets_before_publishing(self):
        device = self.own(make_device(self.create))
        query = method(device, 108, PTR, PTR, U32, U32, PTR, PTR)
        total = AllocationInfo()
        details = (AllocationPlacement * 3)()
        aligned = 1 << 22
        requests = (AllocationDesc * 3)(
            AllocationDesc(1, 0, 65, 1, 1, 1, 0, 1, 0, 1, 0),
            AllocationDesc(3, 0, 1, 1, 1, 1, 28, 4, 0, 0, 1),
            AllocationDesc(1, aligned, 111, 1, 1, 1, 0, 1, 0, 1, 0),
        )
        self.assertEqual((c.sizeof(AllocationDesc), c.sizeof(AllocationPlacement)), (64, 24))
        self.assertEqual(query(c.byref(total), device, 1, 3, requests, details), c.addressof(total))
        self.assertEqual((total.size, total.alignment), (aligned + 65536, aligned))
        self.assertEqual(
            [(entry.offset, entry.alignment, entry.size) for entry in details],
            [(0, 65536, 65536), (65536, 65536, 65536), (aligned, aligned, 65536)],
        )
        query(c.byref(total), device, 1, 3, requests, None)
        self.assertEqual((total.size, total.alignment), (aligned + 65536, aligned))

        guard = bytes(details)
        requests[2].width = 0
        query(c.byref(total), device, 1, 3, requests, details)
        self.assertEqual((total.size, total.alignment), ((1 << 64) - 1, 0))
        self.assertEqual(bytes(details), guard)

    def test_resource_allocation_handles_empty_invalid_and_overflowing_inputs(self):
        device = self.own(make_device(self.create))
        query = method(device, 25, PTR, PTR, U32, U32, PTR)
        result = AllocationInfo()
        query(c.byref(result), device, 0, 0, None)
        self.assertEqual((result.size, result.alignment), (0, 65536))
        limit = (1 << 64) - 1
        desc = TextureDesc(1, 0, limit, 1, 1, 1, 0, 1, 0, 1, 0)
        for mask, item in ((0, None), (0, c.byref(desc)), (2, c.byref(desc))):
            query(c.byref(result), device, mask, 1, item)
            self.assertEqual((result.size, result.alignment), (limit, 0))
        self.assertIsNone(query(None, device, 0, 1, c.byref(desc)))

    def test_command_queue_rejects_bad_requests_and_clears_the_output(self):
        device = make_device(self.create)
        try:
            create = method(device, 8, HR, PTR, PTR, OUT)
            desc = QueueDesc(0, 0, 0, 0)
            iid = guid(COMMAND_QUEUE)
            self.assertEqual(create(device, c.byref(desc), iid, None), E_POINTER)
            for descriptor, interface, expected in (
                (None, iid, INVALID_ARGUMENT),
                (c.byref(desc), None, INVALID_ARGUMENT),
                (c.byref(desc), guid(XBOX_DEVICE11), NO_INTERFACE),
                (c.byref(QueueDesc(1, 0, 0, 0)), iid, INVALID_ARGUMENT),
                (c.byref(QueueDesc(0, 0, 0, 2)), iid, INVALID_ARGUMENT),
            ):
                out = PTR(1)
                self.assertEqual(create(device, descriptor, interface, c.byref(out)), expected)
                self.assertIsNone(out.value)
        finally:
            self.assertEqual(method(device, 2, U32)(device), 0)

    def test_command_queues_own_their_host_queue_and_guest_parent(self):
        device = make_device(self.create)
        device_release = method(device, 2, U32)
        create = method(device, 8, HR, PTR, PTR, OUT)
        queues = []
        try:
            for kind in (0, 2, 3):
                out = PTR()
                desc = QueueDesc(kind, 0, 0, 1)
                self.assertEqual(create(device, c.byref(desc), guid(COMMAND_QUEUE), c.byref(out)), OK)
                self.assertTrue(out.value)
                queues.append(out)
                self.addCleanup(lambda queue=out: self.assertEqual(method(queue, 2, U32)(queue), 0))
            self.assertEqual(len({queue.value for queue in queues}), 3)
        finally:
            refs = device_release(device)

        self.assertEqual(refs, len(queues))
        for queue, kind in zip(queues, (0, 2, 3)):
            with self.subTest(kind=kind):
                self.assertEqual(U32.from_address(queue.value + 0x10).value, kind)
                desc = QueueDesc()
                method(queue, 28, None, PTR)(queue, c.byref(desc))
                self.assertEqual((desc.kind, desc.priority, desc.flags, desc.nodes), (kind, 0, 0, 1))
                child = PTR()
                self.assertEqual(method(queue, 0, HR, PTR, OUT)(queue, guid(DEVICE_CHILD), c.byref(child)), OK)
                self.assertEqual(child.value, queue.value)
                self.assertEqual(method(queue, 2, U32)(child), 1)
                parent = PTR()
                self.assertEqual(method(queue, 7, HR, PTR, OUT)(queue, guid(XBOX_DEVICE11), c.byref(parent)), OK)
                self.assertEqual(parent.value, device.value)
                device_release(parent)
        frequency = c.c_uint64()
        self.assertEqual(method(queues[0], 18, HR, PTR)(queues[0], c.byref(frequency)), OK)
        self.assertGreater(frequency.value, 0)
        self.assertEqual(method(queues[0], 6, HR, c.c_wchar_p)(queues[0], "SXNG queue verification"), OK)

    def test_command_queue_x_translates_placement_to_the_host_node(self):
        device = self.own(make_device(self.create))
        create = method(device, 48, HR, PTR, PTR, OUT)
        self.assertEqual(c.sizeof(QueueDescX), 16)
        for kind, flags, engine, index in ((0, 1, 7, 9), (2, 0, 1, 0), (2, 0, 7, 9), (3, 0, 7, 9)):
            with self.subTest(kind=kind, engine=engine, index=index):
                queue = PTR()
                xbox = QueueDescX(kind, flags, engine, index)
                self.assertEqual(create(device, c.byref(xbox), guid(COMMAND_QUEUE), c.byref(queue)), OK)
                self.assertTrue(queue.value)
                self.own(queue)
                desc = QueueDesc()
                method(queue, 28, None, PTR)(queue, c.byref(desc))
                self.assertEqual((desc.kind, desc.priority, desc.flags, desc.nodes), (kind, 0, flags, 1))
                if kind == 0:
                    frequency = c.c_uint64()
                    self.assertEqual(method(queue, 18, HR, PTR)(queue, c.byref(frequency)), OK)
                    self.assertGreater(frequency.value, 0)
                parent = PTR()
                self.assertEqual(method(queue, 7, HR, PTR, OUT)(queue, guid(XBOX_DEVICE11), c.byref(parent)), OK)
                self.assertEqual(parent.value, device.value)
                method(parent, 2, U32)(parent)

    def test_command_queue_x_uses_the_same_validation_and_output_contract(self):
        device = self.own(make_device(self.create))
        create = method(device, 48, HR, PTR, PTR, OUT)
        desc = QueueDescX(2, 0, 0, 0)
        iid = guid(COMMAND_QUEUE)
        self.assertEqual(create(device, c.byref(desc), iid, None), E_POINTER)
        for descriptor, interface, expected in (
            (None, iid, INVALID_ARGUMENT),
            (c.byref(desc), None, INVALID_ARGUMENT),
            (c.byref(desc), guid(XBOX_DEVICE11), NO_INTERFACE),
            (c.byref(QueueDescX(1, 0, 0, 0)), iid, INVALID_ARGUMENT),
        ):
            out = PTR(1)
            self.assertEqual(create(device, descriptor, interface, c.byref(out)), expected)
            self.assertIsNone(out.value)

    def test_command_allocator_owns_its_device_and_resets_the_native_allocator(self):
        device = make_device(self.create)
        create = method(device, 9, HR, U32, PTR, OUT)
        allocators = []
        try:
            for kind in (0, 1, 2, 3):
                out = PTR()
                self.assertEqual(create(device, kind, guid(COMMAND_ALLOCATOR), c.byref(out)), OK)
                self.assertTrue(out.value)
                allocators.append(self.own(out))
        finally:
            refs = method(device, 2, U32)(device)
        self.assertEqual(refs, len(allocators))
        self.assertEqual(len({allocator.value for allocator in allocators}), 4)
        for kind, allocator in enumerate(allocators):
            with self.subTest(kind=kind):
                self.assertEqual(U32.from_address(allocator.value + 0x10).value, kind)
                self.assertEqual(method(allocator, 8, HR)(allocator), OK)
                self.assertEqual(method(allocator, 6, HR, c.c_wchar_p)(allocator, "SXNG allocator verification"), OK)
                identity = PTR()
                self.assertEqual(method(allocator, 0, HR, PTR, OUT)(allocator, guid(IUNKNOWN), c.byref(identity)), OK)
                self.assertEqual(identity.value, allocator.value)
                self.assertEqual(method(identity, 2, U32)(identity), 1)
                parent = PTR()
                self.assertEqual(method(allocator, 7, HR, PTR, OUT)(allocator, guid(XBOX_DEVICE11), c.byref(parent)), OK)
                self.assertEqual(parent.value, device.value)
                self.assertEqual(method(parent, 2, U32)(parent), len(allocators))

    def test_command_allocator_accepts_callback_registration_and_resets(self):
        device = self.own(make_device(self.create))
        allocator = self.command_allocator(device)
        calls = []
        callback = c.WINFUNCTYPE(None)(lambda: calls.append(True))
        context = U32(123)
        register = method(allocator, 9, HR, PTR, PTR)
        self.assertEqual(register(allocator, c.cast(callback, PTR), c.byref(context)), OK)
        commands = self.command_list_x(device, allocator)
        self.assertEqual(method(commands, 9, HR)(commands), OK)
        self.assertEqual(method(allocator, 8, HR)(allocator), OK)
        self.assertEqual(register(allocator, None, None), OK)
        self.assertEqual(calls, [])
        self.assertEqual(context.value, 123)

    def test_command_allocator_rejects_bad_requests_and_clears_the_output(self):
        device = self.own(make_device(self.create))
        create = method(device, 9, HR, U32, PTR, OUT)
        self.assertEqual(create(device, 0, guid(COMMAND_ALLOCATOR), None), E_POINTER)
        for kind, iid, expected in (
            (0, None, INVALID_ARGUMENT),
            (0, guid(COMMAND_QUEUE), NO_INTERFACE),
            (0xFFFFFFFF, guid(COMMAND_ALLOCATOR), INVALID_ARGUMENT),
        ):
            out = PTR(1)
            self.assertEqual(create(device, kind, iid, c.byref(out)), expected)
            self.assertIsNone(out.value)

    def test_command_list_x_opens_closes_and_switches_allocators(self):
        device = self.own(make_device(self.create))
        first = self.command_allocator(device)
        second = self.command_allocator(device)
        create = method(device, 73, HR, PTR, PTR, PTR, PTR, OUT)
        obj = PTR()
        desc = ListDescX(0, 2, 1, 0)
        self.assertEqual(c.sizeof(desc), 16)
        self.assertEqual(create(device, c.byref(desc), first, None, guid(XBOX_GRAPHICS_LIST6), c.byref(obj)), OK)
        self.assertTrue(obj.value)
        self.own(obj)
        self.assertEqual(method(obj, 8, U32)(obj), 0)
        self.assertEqual(c.string_at(obj.value + 0x18, 40), bytes(40))
        inline_state = U32.from_address(obj.value + 0x544)
        inline_state.value = 0x534E4758
        self.assertEqual(method(obj, 6, HR, c.c_wchar_p)(obj, "SXNG graphics list"), OK)
        parent = PTR()
        self.assertEqual(method(obj, 7, HR, PTR, OUT)(obj, guid(XBOX_DEVICE11), c.byref(parent)), OK)
        self.assertEqual(parent.value, device.value)
        method(parent, 2, U32)(parent)
        queried = PTR()
        self.assertEqual(method(obj, 0, HR, PTR, OUT)(obj, guid(IUNKNOWN), c.byref(queried)), OK)
        self.assertEqual(queried.value, obj.value)
        self.assertEqual(method(queried, 2, U32)(queried), 1)

        close = method(obj, 9, HR)
        reset = method(obj, 10, HR, PTR, PTR)
        reset_x = method(obj, 139, HR, PTR, PTR, U32)
        self.assertLess(reset(obj, second, None), 0)
        for allocator, owned_refs in ((first, 2), (second, 1)):
            method(allocator, 1, U32)(allocator)
            self.assertEqual(method(allocator, 2, U32)(allocator), owned_refs)
        self.assertEqual(close(obj), OK)
        self.assertEqual(reset_x(obj, second, None, 2), OK)
        for allocator, owned_refs in ((first, 1), (second, 2)):
            method(allocator, 1, U32)(allocator)
            self.assertEqual(method(allocator, 2, U32)(allocator), owned_refs)
        self.assertEqual(close(obj), OK)
        self.assertEqual(inline_state.value, 0x534E4758)

    def test_command_list_x_records_global_pipeline_wait(self):
        device = self.own(make_device(self.create))
        allocator = self.command_allocator(device)
        obj = self.command_list_x(device, allocator)
        sync_wait = method(obj, 132, None, U32, U32, c.c_uint64, c.c_uint64)
        close = method(obj, 9, HR)
        sync_wait(obj, 0x700000, 0, 0, 0x0000FFFFFFFFFF00)
        self.assertEqual(close(obj), OK)
        self.assertEqual(method(obj, 10, HR, PTR, PTR)(obj, allocator, None), OK)
        with self.assertRaises(OSError) as diagnostic:
            sync_wait(obj, 0x700000, 1, 0, 0x0000FFFFFFFFFF00)
        self.assertEqual(diagnostic.exception.winerror & 0xFFFFFFFF, UNSUPPORTED_SLOT)
        sync_wait(obj, 0x700000, 0, 0, 0x0000FFFFFFFFFF00)
        self.assertEqual(close(obj), OK)

    def test_command_list_x_cache_sync_uses_its_own_recorded_wait(self):
        device = self.own(make_device(self.create))
        allocator = self.command_allocator(device)
        obj = self.command_list_x(device, allocator)
        other = self.command_list_x(device, self.command_allocator(device))
        cache_sync = method(obj, 131, None, U32, U32, c.c_uint64, c.c_uint64)
        global_wait = method(obj, 132, None, U32, U32, c.c_uint64, c.c_uint64)
        close = method(obj, 9, HR)
        reset = method(obj, 10, HR, PTR, PTR)
        size = 0x0000FFFFFFFFFF00
        request = (0xC3C0, 0x80020000, 0, size)

        with self.assertRaises(OSError) as diagnostic:
            cache_sync(obj, *request)
        self.assertEqual(diagnostic.exception.winerror & 0xFFFFFFFF, UNSUPPORTED_SLOT)
        global_wait(obj, 0x700000, 0, 0, size)
        with self.assertRaises(OSError):
            cache_sync(other, *request)
        with self.assertRaises(OSError):
            cache_sync(obj, 0xC3C0, 0x80020000, 1, size)
        cache_sync(obj, *request)
        with self.assertRaises(OSError):
            cache_sync(obj, *request)
        global_wait(obj, 0x700000, 0, 0, size)
        self.assertEqual(close(obj), OK)
        self.assertEqual(reset(obj, allocator, None), OK)
        with self.assertRaises(OSError):
            cache_sync(obj, *request)
        global_wait(obj, 0x700000, 0, 0, size)
        cache_sync(obj, *request)
        self.assertEqual(close(obj), OK)
        self.assertEqual(close(other), OK)

    def test_compute_command_list_pairs_its_wait_and_cache_sync(self):
        device = self.own(make_device(self.create))
        obj = self.command_list_x(device, self.command_allocator(device, 2), 2)
        wait = method(obj, 132, None, U32, U32, c.c_uint64, c.c_uint64)
        cache = method(obj, 131, None, U32, U32, c.c_uint64, c.c_uint64)
        size = 0x0000FFFFFFFFFF00
        with self.assertRaises(OSError):
            wait(obj, 0x700000, 0, 0, size)
        with self.assertRaises(OSError):
            cache(obj, 0xC380, 0x20000, 0, size)
        wait(obj, 0x100000, 0, 0, size)
        with self.assertRaises(OSError):
            cache(obj, 0xC3C0, 0x80020000, 0, size)
        cache(obj, 0xC380, 0x20000, 0, size)
        with self.assertRaises(OSError):
            cache(obj, 0xC380, 0x20000, 0, size)
        self.assertEqual(method(obj, 9, HR)(obj), OK)

    def test_texture_cache_action_requires_an_open_direct_list_and_global_range(self):
        device = self.own(make_device(self.create))
        obj = self.command_list_x(device, self.command_allocator(device))
        compute = self.command_list_x(device, self.command_allocator(device, 2), 2)
        cache = method(obj, 131, None, U32, U32, U64, U64)
        size = 0x0000FFFFFFFFFF00
        with self.assertRaises(OSError):
            cache(compute, 0xC280, 0x20000, 0, size)
        with self.assertRaises(OSError):
            cache(obj, 0xC280, 0x20000, 1, size)
        cache(obj, 0xC280, 0x20000, 0, size)
        self.assertEqual(method(obj, 9, HR)(obj), OK)
        with self.assertRaises(OSError):
            cache(obj, 0xC280, 0x20000, 0, size)
        self.assertEqual(method(compute, 9, HR)(compute), OK)

    def test_command_list_x_rejects_bad_requests_and_clears_the_output(self):
        device = self.own(make_device(self.create))
        create = method(device, 73, HR, PTR, PTR, PTR, PTR, OUT)
        direct = self.command_allocator(device)
        compute = self.command_allocator(device, 2)
        foreign = self.command_allocator(self.own(make_device(self.create)))
        desc = c.byref(ListDescX(0, 2, 1, 0))
        iid = guid(XBOX_GRAPHICS_LIST6)
        self.assertEqual(create(device, desc, direct, None, iid, None), E_POINTER)
        for descriptor, allocator, pipeline, interface, expected in (
            (None, direct, None, iid, INVALID_ARGUMENT),
            (desc, None, None, iid, INVALID_ARGUMENT),
            (desc, compute, None, iid, INVALID_ARGUMENT),
            (desc, foreign, None, iid, INVALID_ARGUMENT),
            (desc, device, None, iid, INVALID_ARGUMENT),
            (desc, direct, device, iid, INVALID_ARGUMENT),
            (c.byref(ListDescX(0, 4, 1, 0)), direct, None, iid, NOT_IMPLEMENTED),
            (c.byref(ListDescX(0, 2, 2, 0)), direct, None, iid, INVALID_ARGUMENT),
            (c.byref(ListDescX(0, 2, 1, 1)), direct, None, iid, NOT_IMPLEMENTED),
            (desc, direct, None, guid(COMMAND_ALLOCATOR), NO_INTERFACE),
        ):
            out = PTR(1)
            self.assertEqual(create(device, descriptor, allocator, pipeline, interface, c.byref(out)), expected)
            self.assertIsNone(out.value)

    def test_fence_validates_its_interface_and_owns_its_device(self):
        device = make_device(self.create)
        initial = (1 << 35) + 8
        try:
            create = method(device, 36, HR, c.c_uint64, U32, PTR, OUT)
            self.assertEqual(create(device, initial, 0, guid(FENCE), None), E_POINTER)
            for flags, iid, expected in ((0, None, INVALID_ARGUMENT),
                                         (0, guid(COMMAND_QUEUE), NO_INTERFACE),
                                         (0x80000000, guid(FENCE), INVALID_ARGUMENT)):
                out = PTR(1)
                self.assertEqual(create(device, initial, flags, iid, c.byref(out)), expected)
                self.assertIsNone(out.value)
            fence = self.fence(device, initial)
        finally:
            refs = method(device, 2, U32)(device)
        self.assertEqual(refs, 1)
        self.assertEqual(method(fence, 8, c.c_uint64)(fence), initial)
        self.assertEqual(method(fence, 11, U32)(fence), 0)
        self.assertEqual(method(fence, 9, HR, c.c_uint64, PTR)(fence, initial, None), OK)
        identity = PTR()
        self.assertEqual(method(fence, 0, HR, PTR, OUT)(fence, guid(IUNKNOWN), c.byref(identity)), OK)
        self.assertEqual(identity.value, fence.value)
        self.assertEqual(method(fence, 2, U32)(identity), 1)
        parent = PTR()
        self.assertEqual(method(fence, 7, HR, PTR, OUT)(fence, guid(XBOX_DEVICE11), c.byref(parent)), OK)
        self.assertEqual(parent.value, device.value)
        self.assertEqual(method(parent, 2, U32)(parent), 1)

    def test_fence_orders_a_real_queue_wait_and_signal(self):
        device = self.own(make_device(self.create))
        queue = PTR()
        create = method(device, 8, HR, PTR, PTR, OUT)
        self.assertEqual(create(device, c.byref(QueueDesc(0, 0, 0, 1)), guid(COMMAND_QUEUE), c.byref(queue)), OK)
        self.assertTrue(queue.value)
        self.own(queue)
        kernel = c.WinDLL("kernel32", use_last_error=True)
        event = bind(kernel, "CreateEventW", PTR, PTR, c.c_int, c.c_int, c.c_wchar_p)(None, 0, 0, None)
        self.assertTrue(event, c.get_last_error())
        self.addCleanup(bind(kernel, "CloseHandle", c.c_int, PTR), event)
        gate, done = self.fence(device, 0), self.fence(device, 0, flags=1)
        unrelated = self.fence(self.own(make_device(self.create)), 0)
        self.assertEqual(method(done, 11, U32)(done), 1)
        wait_event = bind(kernel, "WaitForSingleObject", U32, PTR, U32)
        queue_signal = method(queue, 16, HR, PTR, c.c_uint64)
        queue_wait = method(queue, 17, HR, PTR, c.c_uint64)
        cpu_signal = method(gate, 10, HR, c.c_uint64)
        self.assertEqual(queue_wait(queue, unrelated, 1), INVALID_ARGUMENT)
        self.assertEqual(queue_signal(queue, queue, 1), INVALID_ARGUMENT)
        self.assertEqual(method(done, 9, HR, c.c_uint64, PTR)(done, 9, event), OK)
        self.assertEqual(queue_wait(queue, gate, 7), OK)
        try:
            self.assertEqual(queue_signal(queue, done, 9), OK)
            self.assertEqual(wait_event(event, 0), 0x102)
            self.assertEqual(method(done, 8, c.c_uint64)(done), 0)
        finally:
            self.assertEqual(cpu_signal(gate, 7), OK)
        self.assertEqual(wait_event(event, 5000), 0)
        self.assertEqual(method(done, 8, c.c_uint64)(done), 9)

    def test_queue_page_aliases_and_reset_preserve_deferred_recordings(self):
        import check_xmem as memory

        class MappingRange(c.Structure):
            _fields_ = [("kind", U32), ("first", U32), ("count", U32)]

        class MappingBatch(c.Structure):
            _fields_ = [("destination", U64), ("count", U32), ("ranges", c.POINTER(MappingRange))]

        memory.XMEM = self.modules[0]
        source, destination = (memory.reserve_graphics(6) for _ in range(2))
        frames = memory.physical_frames(6)
        self.addCleanup(memory.release_frames, frames)
        for base in (source, destination):
            self.addCleanup(memory.release_placeholder, base, 6)
            self.addCleanup(memory.map_frames, base, 6)
        self.assertEqual(memory.map_frames(source, 6, frames), source)
        c.memmove(source + PAGE_BYTES, b"left", 4)
        c.memmove(source + 2 * PAGE_BYTES, b"right", 5)

        device = self.own(make_device(self.create))
        queue = PTR()
        create = method(device, 8, HR, PTR, PTR, OUT)
        self.assertEqual(create(device, c.byref(QueueDesc(0, 0, 0, 1)), guid(COMMAND_QUEUE), c.byref(queue)), OK)
        self.own(queue)
        gate, done = self.fence(device, 0), self.fence(device, 0)
        kernel = c.WinDLL("kernel32", use_last_error=True)
        event = bind(kernel, "CreateEventW", PTR, PTR, c.c_int, c.c_int, c.c_wchar_p)(None, 0, 0, None)
        self.assertTrue(event, c.get_last_error())
        self.addCleanup(bind(kernel, "CloseHandle", c.c_int, PTR), event)
        wait_event = bind(kernel, "WaitForSingleObject", U32, PTR, U32)
        cpu_signal = method(gate, 10, HR, U64)
        copy = method(queue, 31, None, U32, PTR, U64, U32, U32)
        ranges = (MappingRange * 2)(MappingRange(1, 1, 1), MappingRange(1, 2, 1))
        batch = MappingBatch(destination, len(ranges), ranges)
        first = self.command_allocator(device)
        second = self.command_allocator(device)
        commands = self.command_list_x(device, first)
        write = method(commands, 71, None, U64, U32, U32, U32)
        close = method(commands, 9, HR)
        reset_x = method(commands, 139, HR, PTR, PTR, U32)
        execute = method(queue, 10, None, U32, PTR)
        command_array = (PTR * 1)(commands)
        first_word = U32.from_address(source + PAGE_BYTES + 16)
        second_word = U32.from_address(source + 2 * PAGE_BYTES + 16)
        write(commands, c.addressof(first_word), 0x11223344, 0, 0)
        self.assertEqual(close(commands), OK)
        self.assertEqual(method(done, 9, HR, U64, PTR)(done, 1, event), OK)
        self.assertEqual(method(queue, 17, HR, PTR, U64)(queue, gate, 1), OK)
        try:
            copy(queue, 1, c.byref(batch), source, 6, 0)
            ranges[0].first = 0
            execute(queue, 1, command_array)
            self.assertEqual(method(first, 8, HR)(first), INVALID_ARGUMENT)
            self.assertEqual(reset_x(commands, second, None, 2), OK)
            write(commands, c.addressof(second_word), 0x55667788, 0, 0)
            self.assertEqual(close(commands), OK)
            execute(queue, 1, command_array)
            self.assertEqual(method(second, 8, HR)(second), INVALID_ARGUMENT)
            self.assertEqual((first_word.value, second_word.value), (0, 0))
            self.assertNotEqual(memory.validate_range(destination, 2 * PAGE_BYTES, mapped=True), 0)
            self.assertEqual(wait_event(event, 0), 0x102)
        finally:
            self.assertEqual(method(queue, 16, HR, PTR, U64)(queue, done, 1), OK)
            self.assertEqual(cpu_signal(gate, 1), OK)
            self.assertEqual(wait_event(event, 5000), 0)
        self.assertEqual(c.string_at(destination, 4), b"left")
        self.assertEqual(c.string_at(destination + PAGE_BYTES, 5), b"right")
        self.assertEqual(U32.from_address(destination + 16).value, 0x11223344)
        self.assertEqual(U32.from_address(destination + PAGE_BYTES + 16).value, 0x55667788)
        for allocator in (first, second):
            self.assertEqual(method(allocator, 8, HR)(allocator), OK)
        self.assertNotEqual(memory.validate_range(destination + 2 * PAGE_BYTES, PAGE_BYTES, mapped=True), 0)

        seed = (memory.SIZE_T * 4)(*frames[2:6])
        seed_address = destination + 2 * PAGE_BYTES
        self.assertEqual(memory.map_frames(seed_address, 4, seed), seed_address)
        c.memmove(source + 3 * PAGE_BYTES, b"single", 6)
        c.memmove(source + 4 * PAGE_BYTES, b"clear", 5)
        c.memmove(source + 5 * PAGE_BYTES, b"keep", 4)
        ranges = (MappingRange * 4)(
            MappingRange(0, 1, 2),
            MappingRange(1, 3, 2),
            MappingRange(2, 0xFFFFFFFF, 1),
            MappingRange(3, 0xFFFFFFFF, 1),
        )
        batch = MappingBatch(destination, len(ranges), ranges)
        self.assertEqual(method(done, 9, HR, U64, PTR)(done, 2, event), OK)
        copy(queue, 1, c.byref(batch), source, 6, 0)
        self.assertEqual(method(queue, 16, HR, PTR, U64)(queue, done, 2), OK)
        self.assertEqual(wait_event(event, 5000), 0)

        self.assertEqual(c.string_at(destination, 4), b"left")
        self.assertEqual(c.string_at(destination + PAGE_BYTES, 5), b"right")
        self.assertEqual(c.string_at(destination + 2 * PAGE_BYTES, 6), b"single")
        c.memmove(destination + 2 * PAGE_BYTES, b"shared", 6)
        self.assertEqual(c.string_at(source + 3 * PAGE_BYTES, 6), b"shared")
        self.assertEqual(c.string_at(destination + 3 * PAGE_BYTES, 6), b"shared")
        self.assertNotEqual(memory.validate_range(destination + 4 * PAGE_BYTES, PAGE_BYTES, mapped=True), 0)
        self.assertEqual(memory.validate_range(destination + 4 * PAGE_BYTES, PAGE_BYTES, mapped=False), 0)
        self.assertEqual(c.string_at(source + 4 * PAGE_BYTES, 5), b"clear")
        self.assertEqual(c.string_at(destination + 5 * PAGE_BYTES, 4), b"keep")

    def test_guest_fence_events_survive_queue_release_and_rewind(self):
        device = self.own(make_device(self.create))
        gate = self.fence(device, 0)
        initial = 2
        done = self.fence(device, initial)
        final = self.fence(device, 0)
        completion_address = method(done, 12, c.c_uint64)
        address = completion_address(done)
        self.assertTrue(address)
        self.assertEqual(address % c.alignment(c.c_uint64), 0)
        completion = c.c_uint64.from_address(address)
        self.assertEqual(completion.value, initial)
        kernel = c.WinDLL("kernel32", use_last_error=True)
        event = bind(kernel, "CreateEventW", PTR, PTR, c.c_int, c.c_int, c.c_wchar_p)(None, 0, 0, None)
        self.assertTrue(event, c.get_last_error())
        self.addCleanup(bind(kernel, "CloseHandle", c.c_int, PTR), event)
        wait_event = bind(kernel, "WaitForSingleObject", U32, PTR, U32)
        queue = PTR()
        create = method(device, 8, HR, PTR, PTR, OUT)
        self.assertEqual(create(device, c.byref(QueueDesc(0, 0, 0, 1)), guid(COMMAND_QUEUE), c.byref(queue)), OK)
        queue_wait = method(queue, 17, HR, PTR, c.c_uint64)
        queue_signal = method(queue, 16, HR, PTR, c.c_uint64)
        cpu_signal = method(gate, 10, HR, c.c_uint64)
        try:
            try:
                self.assertEqual(queue_wait(queue, gate, 1), OK)
                self.assertEqual(queue_signal(queue, done, 9), OK)
                self.assertEqual(queue_wait(queue, gate, 2), OK)
                self.assertEqual(queue_signal(queue, done, 3), OK)
                self.assertEqual(queue_signal(queue, final, 1), OK)
                self.assertEqual(method(done, 9, HR, c.c_uint64, PTR)(done, 9, event), OK)
            finally:
                self.assertEqual(method(queue, 2, U32)(queue), 0)
            self.assertEqual(wait_event(event, 0), 0x102)
            self.assertEqual(completion.value, initial)
            self.assertEqual(cpu_signal(gate, 1), OK)
            self.assertEqual(wait_event(event, 5000), 0)
            self.assertEqual(completion.value, 9)
            self.assertEqual(method(done, 8, c.c_uint64)(done), 9)
            self.assertEqual(method(final, 9, HR, c.c_uint64, PTR)(final, 1, event), OK)
            self.assertEqual(wait_event(event, 0), 0x102)
        finally:
            self.assertEqual(cpu_signal(gate, 2), OK)
        self.assertEqual(wait_event(event, 5000), 0)
        self.assertEqual(completion.value, 3)
        self.assertEqual(method(done, 8, c.c_uint64)(done), 3)
        self.assertEqual(method(done, 10, HR, c.c_uint64)(done, 7), OK)
        self.assertEqual(completion.value, 7)
        self.assertEqual(completion_address(done), address)
        self.assertEqual(method(done, 8, c.c_uint64)(done), 7)

    def test_unimplemented_abi_slot_stops_with_a_diagnostic_exception(self):
        child = subprocess.run(
            [sys.executable, "-B", __file__, str(DIRECTORY), "--unsupported"], capture_output=True,
            creationflags=subprocess.CREATE_NO_WINDOW, timeout=20,
        )
        self.assertEqual(child.returncode & 0xFFFFFFFF, UNSUPPORTED_SLOT, child.stderr)

    def test_frame_abi_preserves_origin_tokens_and_reports_empty_statistics(self):
        device = self.own(make_device(self.create))
        other = self.own(make_device(self.create))
        interval = method(device, 78, HR, PTR, U32, U32, U32)
        schedule = method(device, 79, HR, U32, U32, PTR, U32)
        wait = method(device, 80, HR, U32, U32, PTR, U32, PTR)
        statistics = method(device, 81, HR, c.c_uint64, U32, PTR, PTR)
        token = c.c_uint64(123)
        count = U32(4)
        entries = c.create_string_buffer(b"unchanged")

        self.assertEqual(interval(device, None, 2_000_000, 2, 0), OK)
        self.assertEqual(schedule(device, 0, 0, None, 0), OK)
        self.assertEqual(wait(device, 0, 0, None, 0, c.byref(token)), 1)
        self.assertEqual(token.value, 123)
        self.assertEqual(wait(device, 0, 0, None, 2, c.byref(token)), 1)
        self.assertEqual(token.value, 1)
        self.assertEqual(wait(device, 2, 0, None, 2, c.byref(token)), 1)
        self.assertEqual(token.value, 1)
        self.assertEqual(wait(device, 0, 0, None, 2, 1), E_POINTER)

        self.assertEqual(interval(device, None, 0, 2, 0), OK)
        self.assertEqual(wait(device, 0, 500, None, 0, c.byref(token)), OK)
        self.assertEqual(token.value, 2)
        for kind in (1, 2):
            self.assertEqual(wait(device, kind, 500, None, 0, c.byref(token)), OK)
            self.assertEqual(token.value, 2)
        self.assertEqual(wait(other, 0, 0, None, 2, c.byref(token)), 1)
        self.assertEqual(token.value, 1)

        self.assertEqual(statistics(device, 2, 7, c.byref(count), entries), OK)
        self.assertEqual(count.value, 0)
        self.assertEqual(entries.value, b"unchanged")
        self.assertEqual(statistics(device, 2, 7, None, None), OK)
        self.assertEqual(statistics(device, 2, 7, 1, None), E_POINTER)

    def test_concurrent_waits_for_one_frame_event_consume_the_tick_once(self):
        device = self.own(make_device(self.create))
        interval = method(device, 78, HR, PTR, U32, U32, U32)
        wait = method(device, 80, HR, U32, U32, PTR, U32, PTR)
        ready = Barrier(3, timeout=5)

        def wait_for_flip():
            ready.wait()
            return wait(device, 2, 600, None, 0, None)

        with ThreadPoolExecutor(max_workers=2) as pool:
            results = [pool.submit(wait_for_flip) for _ in range(2)]
            self.assertEqual(interval(device, None, 400_000, 1, 0), OK)
            ready.wait()
            self.assertEqual(sorted(result.result(timeout=3) for result in results), [OK, 1])

    def test_frame_interval_change_recomputes_an_in_flight_wait(self):
        device = self.own(make_device(self.create))
        interval = method(device, 78, HR, PTR, U32, U32, U32)
        wait = method(device, 80, HR, U32, U32, PTR, U32, PTR)
        entered = Event()

        def wait_for_flip():
            entered.set()
            return wait(device, 2, 500, None, 0, None)

        self.assertEqual(interval(device, None, 4_000_000, 1, 0), OK)
        with ThreadPoolExecutor(max_workers=1) as pool:
            result = pool.submit(wait_for_flip)
            self.assertTrue(entered.wait(timeout=2))
            sleep(0.030)
            self.assertFalse(result.done())
            self.assertEqual(interval(device, None, 10_000, 1, 0), OK)
            self.assertEqual(result.result(timeout=2), OK)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("directory", type=Path)
    parser.add_argument("--unsupported", action="store_true")
    selected = parser.parse_args()
    DIRECTORY = selected.directory.resolve(strict=True)
    if selected.unsupported:
        c.WinDLL("kernel32").SetErrorMode(0x8003)
        modules, create = exports(DIRECTORY)
        device = make_device(create)
        try:
            method(device, 159, None)(device)
        except OSError as error:
            raise SystemExit(error.winerror) from error
        raise AssertionError("an unsupported slot returned to the caller")
    unittest.main(argv=[__file__], verbosity=2)
