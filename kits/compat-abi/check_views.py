"""Verify copied Xbox CBV, SRV and UAV descriptors with a native compute readback."""

import argparse
import ctypes as c
from pathlib import Path
import struct
import unittest

from check_abi import HR, INVALID_ARGUMENT, NOT_IMPLEMENTED, OUT, PTR, U32, U64, RootDesc, VersionedRoot, bind, blob_bytes
from check_descriptors import HEAP_IID, HeapDesc, PlacedHeap
from check_device import (
    COMMAND_ALLOCATOR, COMMAND_QUEUE, FENCE, UNSUPPORTED_SLOT, XBOX_GRAPHICS_LIST6,
    HeapProperties, ListDescX, QueueDesc, exports, guid, make_device, method,
)
from check_gpu_copy import RESOURCE, BufferDesc, Range


ROOT_SIGNATURE = "c54a6b66-72df-4ee8-8be5-a946a1429214"
PIPELINE = "765a30f3-f624-4c6f-a828-ace948622445"
ADDRESS = c.c_size_t
DIRECTORY = None
HEAP_COUNT = 1_245_184
STRIDE = 32
VIEW_COUNT = 4
ARRAY_LENGTH = 64
R32_UINT = 42
BUFFER = 1
DEFAULT_COMPONENT_MAPPING = 0x1688
SHADER = b"""
cbuffer Operands : register(b0) { uint multiplier; uint mask; }
Buffer<uint> input_data : register(t0);
Buffer<uint> absent_data : register(t1);
RWBuffer<uint> output_data : register(u0);

[numthreads(64, 1, 1)]
void main(uint3 id : SV_DispatchThreadID)
{
    output_data[id.x] = ((input_data[id.x] * multiplier) ^ mask) + absent_data[id.x];
}
"""


class DescriptorRange(c.Structure):
    _fields_ = [
        ("kind", U32), ("count", U32), ("register", U32),
        ("space", U32), ("offset", U32),
    ]


class DescriptorTable(c.Structure):
    _fields_ = [("count", U32), ("ranges", PTR)]


class RootTableParameter(c.Structure):
    _fields_ = [("kind", U32), ("table", DescriptorTable), ("visibility", U32)]


class ComputeDesc(c.Structure):
    _fields_ = [("root", PTR), ("shader", PTR), ("size", ADDRESS)]


class Transition(c.Structure):
    _fields_ = [
        ("kind", U32), ("flags", U32), ("resource", PTR),
        ("subresource", U32), ("before", U32), ("after", U32),
    ]


def compile_shader():
    compiler = c.WinDLL("d3dcompiler_47.dll", winmode=0x800)
    compile_hlsl = bind(
        compiler, "D3DCompile", HR, c.c_char_p, ADDRESS, c.c_char_p, PTR, PTR,
        c.c_char_p, c.c_char_p, U32, U32, OUT, OUT,
    )
    result, errors = PTR(), PTR()
    status = compile_hlsl(
        SHADER, len(SHADER), b"sxng-descriptor-check.hlsl", None, None,
        b"main", b"cs_5_1", 1 << 11, 0, c.byref(result), c.byref(errors),
    )
    details = blob_bytes(errors).decode(errors="replace") if errors.value else ""
    if status != 0:
        raise RuntimeError(f"D3DCompile failed 0x{status & 0xFFFFFFFF:08X} {details}")
    return c.create_string_buffer(blob_bytes(result))


class DescriptorCompute(unittest.TestCase):
    def setUp(self):
        self.modules, create = exports(DIRECTORY)
        self.device = self.own(make_device(create))

    def own(self, obj):
        self.assertTrue(obj.value)
        release = method(obj, 2, U32)
        self.addCleanup(lambda: release(obj) if obj.value else None)
        return obj

    def create_object(self, slot, iid, argtypes, *args):
        factory = method(self.device, slot, HR, *argtypes, PTR, OUT)
        obj = PTR()
        status = factory(self.device, *args, guid(iid), c.byref(obj))
        self.assertEqual(status, 0, f"device slot {slot} returned 0x{status & 0xFFFFFFFF:08X}")
        return self.own(obj)

    def heap(self, count, shader_visible):
        desc = PlacedHeap(HeapDesc(0, count, shader_visible, 1), 0, 0)
        return self.create_object(14, HEAP_IID, (PTR,), c.byref(desc))

    def buffer(self, size, heap, state, flags=0):
        desc = BufferDesc(BUFFER, 0, size, 1, 1, 1, 0, 1, 0, 1, flags)
        return self.create_object(
            27, RESOURCE, (PTR, U32, PTR, U32, PTR),
            c.byref(HeapProperties(heap, 0, 0, 1, 1)), 0, c.byref(desc), state, None,
        )

    def write_upload(self, resource, offset, data):
        mapped = PTR()
        self.assertEqual(method(resource, 8, HR, U32, PTR, OUT)(
            resource, 0, c.byref(Range(0, 0)), c.byref(mapped),
        ), 0)
        self.assertTrue(mapped.value)
        try:
            c.memmove(mapped.value + offset, data, len(data))
        finally:
            method(resource, 9, None, U32, PTR)(resource, 0, c.byref(Range(offset, offset + len(data))))

    def root_signature(self):
        self.assertEqual(c.sizeof(DescriptorRange), 20)
        self.assertEqual(c.sizeof(RootTableParameter), 32)
        ranges = (DescriptorRange * 3)(
            DescriptorRange(2, 1, 0, 0, 0),
            DescriptorRange(0, 2, 0, 0, 0xFFFFFFFF),
            DescriptorRange(1, 1, 0, 0, 0xFFFFFFFF),
        )
        table = RootTableParameter(0, DescriptorTable(len(ranges), c.addressof(ranges)), 0)
        request = VersionedRoot(1, RootDesc(1, c.addressof(table), 0, None, 0))
        serialize = bind(self.modules[1], "D3D12SerializeVersionedRootSignature", HR, PTR, OUT, OUT)
        blob, errors = PTR(), PTR()
        status = serialize(c.byref(request), c.byref(blob), c.byref(errors))
        details = blob_bytes(errors).decode(errors="replace") if errors.value else ""
        self.assertEqual(status, 0, details)
        data = blob_bytes(blob)
        return self.create_object(16, ROOT_SIGNATURE, (U32, c.c_char_p, ADDRESS), 0, data, len(data))

    def assert_diagnostic(self, call, *args):
        with self.assertRaises(OSError) as diagnostic:
            call(*args)
        self.assertEqual(diagnostic.exception.winerror & 0xFFFFFFFF, UNSUPPORTED_SLOT)

    def test_device_rejects_misaligned_handles_and_non_dxbc_programs(self):
        words = (U32 * 10)(R32_UINT, BUFFER, DEFAULT_COMPONENT_MAPPING, 0, 0, 0, 1)
        foreign_record = (U64 * 5)(*[0x5A5A5A5A5A5A5A5A] * 5)
        original = bytes(foreign_record)
        create_srv = method(self.device, 18, None, PTR, PTR, ADDRESS)
        self.assert_diagnostic(create_srv, self.device, None, c.byref(words), c.addressof(foreign_record) + 1)
        self.assertEqual(bytes(foreign_record), original)

        rejected = PTR(1)
        create_root = method(self.device, 16, HR, U32, PTR, ADDRESS, PTR, OUT)
        self.assertEqual(create_root(self.device, 0, None, 0, guid(ROOT_SIGNATURE), c.byref(rejected)),
                         INVALID_ARGUMENT)
        self.assertIsNone(rejected.value)
        root = self.root_signature()
        invalid_shader = c.create_string_buffer(b"NOPE")
        desc = ComputeDesc(root, c.addressof(invalid_shader), 4)
        pipeline = method(self.device, 11, HR, PTR, PTR, OUT)
        rejected = PTR(1)
        self.assertEqual(pipeline(self.device, c.byref(desc), guid(PIPELINE), c.byref(rejected)),
                         NOT_IMPLEMENTED)
        self.assertIsNone(rejected.value)

    def test_shader_reads_copied_cbv_and_srv_and_writes_uav(self):
        self.assertEqual(c.sizeof(Transition), 32)
        device = self.device
        root = self.root_signature()
        shader = compile_shader()
        desc = ComputeDesc(root, c.addressof(shader), len(shader) - 1)
        program = self.create_object(11, PIPELINE, (PTR,), c.byref(desc))
        byte_count = ARRAY_LENGTH * c.sizeof(U32)
        input_start, output_start = 17, 5
        constants = self.buffer(512, 2, 0xAC3)
        input_buffer = self.buffer(input_start * 4 + byte_count, 2, 0xAC3)
        output_buffer = self.buffer(output_start * 4 + byte_count, 1, 0, flags=4)
        readback = self.buffer(byte_count, 3, 0x400)
        multiplier, mask = 17, 0xA53C0807
        payload = [(0x7F12AB4D + index * 0x9E3779B9) & 0xFFFFFFFF for index in range(ARRAY_LENGTH)]
        self.write_upload(constants, 256, struct.pack("<II", multiplier, mask))
        self.write_upload(input_buffer, input_start * 4, struct.pack(f"<{ARRAY_LENGTH}I", *payload))

        heap = self.heap(HEAP_COUNT, True)
        scratch_records = (U64 * 16)()
        shader_start = method(heap, 10, ADDRESS)(heap)
        scratch = c.addressof(scratch_records)
        address = method(constants, 11, U64)(constants) + 256
        cbv = (U32 * 4)(address & 0xFFFFFFFF, address >> 32, 256, 0)
        srv = (U32 * 10)(R32_UINT, BUFFER, DEFAULT_COMPONENT_MAPPING, 0, input_start, 0, ARRAY_LENGTH)
        null_srv = (U32 * 10)(R32_UINT, BUFFER, DEFAULT_COMPONENT_MAPPING, 0, 0, 0, ARRAY_LENGTH)
        uav = (U32 * 10)(R32_UINT, BUFFER, output_start, 0, ARRAY_LENGTH)
        method(device, 17, None, PTR, ADDRESS)(device, c.byref(cbv), scratch)
        create_srv = method(device, 18, None, PTR, PTR, ADDRESS)
        create_srv(device, input_buffer, c.byref(srv), scratch + STRIDE)
        create_srv(device, None, c.byref(null_srv), scratch + 2 * STRIDE)
        method(device, 19, None, PTR, PTR, PTR, ADDRESS)(
            device, output_buffer, None, c.byref(uav), scratch + 3 * STRIDE,
        )
        method(device, 24, None, U32, ADDRESS, ADDRESS, U32)(
            device, VIEW_COUNT, shader_start, scratch, 0,
        )
        high_table = shader_start + (HEAP_COUNT - VIEW_COUNT) * STRIDE
        c.memmove(high_table, shader_start, VIEW_COUNT * STRIDE)
        c.memset(scratch, 0, VIEW_COUNT * STRIDE)
        c.memset(shader_start, 0, VIEW_COUNT * STRIDE)

        queue = self.create_object(8, COMMAND_QUEUE, (PTR,), c.byref(QueueDesc(0, 0, 0, 1)))
        allocator = self.create_object(9, COMMAND_ALLOCATOR, (U32,), 0)
        commands = self.create_object(
            73, XBOX_GRAPHICS_LIST6, (PTR, PTR, PTR),
            c.byref(ListDescX(0, 6, 1, 0)), allocator, None,
        )
        fence = self.create_object(36, FENCE, (U64, U32), 0, 0)
        method(commands, 25, None, PTR)(commands, program)
        method(commands, 32, None, U32, PTR)(commands, 1, (PTR * 1)(heap))
        method(commands, 33, None, PTR)(commands, root)
        set_table = method(commands, 35, None, U32, ADDRESS)
        dispatch = method(commands, 14, None, U32, U32, U32)
        set_table(commands, 0, high_table + STRIDE)
        self.assert_diagnostic(dispatch, commands, 1, 1, 1)
        set_table(commands, 0, high_table)

        source_slot = high_table + STRIDE
        valid_record = c.string_at(source_slot, STRIDE)
        stale = self.buffer(input_start * 4 + byte_count, 2, 0xAC3)
        create_srv(device, stale, c.byref(srv), source_slot)
        self.assertEqual(method(stale, 2, U32)(stale), 0)
        stale.value = None
        self.assert_diagnostic(dispatch, commands, 1, 1, 1)
        c.memmove(source_slot, valid_record, STRIDE)

        barrier = method(commands, 26, U32, U32, PTR)
        to_uav = Transition(0, 0, output_buffer, 0xFFFFFFFF, 0, 0x8)
        self.assertEqual(barrier(commands, 1, c.byref(to_uav)), 0)
        dispatch(commands, 1, 1, 1)
        to_copy = Transition(0, 0, output_buffer, 0xFFFFFFFF, 0x8, 0x800)
        self.assertEqual(barrier(commands, 1, c.byref(to_copy)), 0)
        method(commands, 15, None, PTR, U64, PTR, U64, U64)(
            commands, readback, 0, output_buffer, output_start * 4, byte_count,
        )
        self.assertEqual(method(commands, 9, HR)(commands), 0)
        method(queue, 10, None, U32, PTR)(queue, 1, (PTR * 1)(commands))
        self.assertEqual(method(queue, 16, HR, PTR, U64)(queue, fence, 1), 0)
        kernel = c.WinDLL("kernel32", use_last_error=True)
        create_event = bind(kernel, "CreateEventW", PTR, PTR, c.c_int, c.c_int, c.c_wchar_p)
        event = create_event(None, 0, 0, None)
        self.assertTrue(event, c.get_last_error())
        self.addCleanup(bind(kernel, "CloseHandle", c.c_int, PTR), event)
        self.assertEqual(method(fence, 9, HR, U64, PTR)(fence, 1, event), 0)
        self.assertEqual(bind(kernel, "WaitForSingleObject", U32, PTR, U32)(event, 5000), 0)
        self.assertEqual(method(fence, 8, U64)(fence), 1)

        mapped = PTR()
        self.assertEqual(method(readback, 8, HR, U32, PTR, OUT)(
            readback, 0, c.byref(Range(0, byte_count)), c.byref(mapped),
        ), 0)
        self.assertTrue(mapped.value)
        try:
            actual = c.string_at(mapped, byte_count)
        finally:
            method(readback, 9, None, U32, PTR)(readback, 0, c.byref(Range(0, 0)))
        expected = [((value * multiplier) & 0xFFFFFFFF) ^ mask for value in payload]
        self.assertEqual(actual, struct.pack(f"<{ARRAY_LENGTH}I", *expected))
        self.assertEqual(method(device, 37, HR)(device), 0)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("directory", type=Path)
    DIRECTORY = parser.parse_args().directory.resolve(strict=True)
    unittest.main(argv=[__file__], verbosity=2)
