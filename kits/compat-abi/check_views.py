"""Verify Xbox views, samplers and GPU resource contents with native readbacks."""

import argparse
import ctypes as c
from pathlib import Path
import struct
import unittest

from check_abi import (
    HR, INVALID_ARGUMENT, NOT_IMPLEMENTED, OUT, PTR, U32, U64, RootDesc, VersionedRoot, VirtualConfig, bind, blob_bytes,
)
from check_descriptors import HEAP_IID, HeapDesc, PlacedHeap
from check_device import (
    COMMAND_ALLOCATOR, COMMAND_QUEUE, FENCE, UNSUPPORTED_SLOT, XBOX_DEVICE11, XBOX_GRAPHICS_LIST6,
    HeapProperties, ListDescX, QueueDesc, exports, guid, make_device, method,
)
from check_gpu_copy import RESOURCE, AddressBufferDesc, BufferDesc, Range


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


TEXTURE2D = 3
TEXTURE2D_VIEW = 4
R8G8B8A8_TYPELESS, R8G8B8A8_UNORM = 27, 28
BC1_UNORM = 71
R16_TYPELESS, D16_UNORM, D32_FLOAT = 53, 55, 40
R24G8_TYPELESS, D24_UNORM_S8_UINT = 44, 45
RENDER_TARGET, DEPTH_WRITE, COPY_SOURCE = 0x4, 0x10, 0x800
TARGET_STRIDE = 128


CONSOLE_SAMPLER_SHADER = b"""
Texture2D<float4> source : register(t0);
SamplerState mip_zero_linear : register(s0);
SamplerState point_mips : register(s1);
SamplerState single_tap : register(s2);
RWTexture2D<uint> target : register(u0);

uint read(SamplerState state, float u, float level)
{
    return (uint)round(source.SampleLevel(state, float2(u, 0.5), level).r * 255);
}

[numthreads(1, 1, 1)]
void main()
{
    target[uint2(0, 0)] = read(mip_zero_linear, 0.25, 1);
    target[uint2(1, 0)] = read(point_mips, 0.25, 1);
    target[uint2(2, 0)] = read(mip_zero_linear, 0.5, 0);
    target[uint2(3, 0)] = read(single_tap, 0.5, 1);
}
"""


def console_sampler(magnify, minify, mip, address=3, minimum=0.0, maximum=100.0, anisotropy=0, compare=0):
    words = (U32 * 27)()
    words[1], words[2], words[3] = magnify, minify, mip
    words[6] = words[7] = words[8] = address
    words[9], words[10] = (struct.unpack("<I", struct.pack("<f", value))[0] for value in (minimum, maximum))
    words[13], words[16] = anisotropy, compare
    return words


class ClearValue(c.Structure):
    _fields_ = [("format", U32), ("values", c.c_float * 4)]


class Footprint(c.Structure):
    _fields_ = [("offset", U64), ("format", U32), ("width", U32), ("height", U32), ("depth", U32), ("pitch", U32)]


class Rect(c.Structure):
    _fields_ = [(name, c.c_int32) for name in ("left", "top", "right", "bottom")]
GREEN_AS_RED = 0x1000 | 1 | 1 << 3 | 2 << 6 | 3 << 9
SAMPLER_STRIDE = 16
TEXTURE_SHADER = b"""
Texture2D<float4> source : register(t0);
SamplerState linear_clamp : register(s0);
SamplerState point_clamp : register(s1);
RWTexture2D<uint> target : register(u0);

uint read(SamplerState state, float u)
{
    return (uint)round(source.SampleLevel(state, float2(u, 0.5), 0).r * 255);
}

[numthreads(1, 1, 1)]
void main()
{
    target[uint2(0, 0)] = read(linear_clamp, 0.5);
    target[uint2(1, 0)] = read(point_clamp, 0.25);
    target[uint2(2, 0)] = read(point_clamp, 0.75);
    target[uint2(3, 0)] = read(linear_clamp, 0);
}
"""

NULL_TEXTURE_SHADER = b"""
Texture1D<uint> one : register(t0);
Texture1DArray<uint> one_array : register(t1);
Texture2D<uint> two : register(t2);
Texture2DArray<uint> two_array : register(t3);
Texture2DMS<uint, 4> samples : register(t4);
Texture2DMSArray<uint, 4> sample_array : register(t5);
Texture3D<uint> three : register(t6);
RWBuffer<uint> output_data : register(u0);
RWTexture1D<uint> write_one : register(u1);
RWTexture1DArray<uint> write_one_array : register(u2);
RWTexture2D<uint> write_two : register(u3);
RWTexture2DArray<uint> write_two_array : register(u4);
RWTexture3D<uint> write_three : register(u5);

[numthreads(1, 1, 1)]
void main()
{
    output_data[0] = 0x12345678;
    output_data[1] = one.Load(int2(0, 0));
    output_data[2] = one_array.Load(int3(0, 0, 0));
    output_data[3] = two.Load(int3(0, 0, 0));
    output_data[4] = two_array.Load(int4(0, 0, 0, 0));
    output_data[5] = samples.Load(int2(0, 0), 0);
    output_data[6] = sample_array.Load(int3(0, 0, 0), 0);
    output_data[7] = three.Load(int4(0, 0, 0, 0));
    write_one[0] = 77;
    write_one_array[uint2(0, 0)] = 77;
    write_two[uint2(0, 0)] = 77;
    write_two_array[uint3(0, 0, 0)] = 77;
    write_three[uint3(0, 0, 0)] = 77;
    DeviceMemoryBarrier();
    output_data[8] = write_one[0];
    output_data[9] = write_one_array[uint2(0, 0)];
    output_data[10] = write_two[uint2(0, 0)];
    output_data[11] = write_two_array[uint3(0, 0, 0)];
    output_data[12] = write_three[uint3(0, 0, 0)];
}
"""


class CopyLocation(c.Structure):
    _fields_ = [
        ("resource", PTR), ("kind", U32), ("padding", U32), ("offset", U64),
        ("format", U32), ("width", U32), ("height", U32), ("depth", U32), ("pitch", U32),
    ]


class Box(c.Structure):
    _fields_ = [(name, U32) for name in ("left", "top", "front", "right", "bottom", "back")]


class SamplerDesc(c.Structure):
    _fields_ = [
        ("filter", U32), ("u", U32), ("v", U32), ("w", U32), ("bias", c.c_float),
        ("anisotropy", U32), ("comparison", U32), ("border", c.c_float * 4),
        ("minimum", c.c_float), ("maximum", c.c_float),
    ]


def subresource(texture, index):
    return CopyLocation(texture, 0, 0, index)


def placed(buffer, offset, width, height, texture_format=R8G8B8A8_UNORM):
    return CopyLocation(buffer, 1, 0, offset, texture_format, width, height, 1, (width * 4 + 255) & ~255)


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


def compile_shader(source=SHADER, profile=b"cs_5_1"):
    compiler = c.WinDLL("d3dcompiler_47.dll", winmode=0x800)
    compile_hlsl = bind(
        compiler, "D3DCompile", HR, c.c_char_p, ADDRESS, c.c_char_p, PTR, PTR,
        c.c_char_p, c.c_char_p, U32, U32, OUT, OUT,
    )
    result, errors = PTR(), PTR()
    status = compile_hlsl(
        source, len(source), b"sxng-descriptor-check.hlsl", None, None,
        b"main", profile, 1 << 11, 0, c.byref(result), c.byref(errors),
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

    def heap(self, count, shader_visible, kind=0):
        desc = PlacedHeap(HeapDesc(kind, count, shader_visible, 1), 0, 0)
        return self.create_object(14, HEAP_IID, (PTR,), c.byref(desc))

    def buffer(self, size, heap, state, flags=0):
        desc = BufferDesc(BUFFER, 0, size, 1, 1, 1, 0, 1, 0, 1, flags)
        return self.create_object(
            27, RESOURCE, (PTR, U32, PTR, U32, PTR),
            c.byref(HeapProperties(heap, 0, 0, 1, 1)), 0, c.byref(desc), state, None,
        )

    def texture(self, width, height, mips, texture_format, state, flags=0, layers=1):
        desc = BufferDesc(TEXTURE2D, 0, width, height, layers, mips, texture_format, 1, 0, 0, flags)
        return self.create_object(
            27, RESOURCE, (PTR, U32, PTR, U32, PTR),
            c.byref(HeapProperties(1, 0, 0, 1, 1)), 0, c.byref(desc), state, None,
        )

    def recorder(self):
        self.queue = self.create_object(8, COMMAND_QUEUE, (PTR,), c.byref(QueueDesc(0, 0, 0, 1)))
        self.allocator = self.create_object(9, COMMAND_ALLOCATOR, (U32,), 0)
        self.commands = self.create_object(
            73, XBOX_GRAPHICS_LIST6, (PTR, PTR, PTR),
            c.byref(ListDescX(0, 6, 1, 0)), self.allocator, None,
        )
        self.fence = self.create_object(36, FENCE, (U64, U32), 0, 0)
        kernel = c.WinDLL("kernel32", use_last_error=True)
        self.event = bind(kernel, "CreateEventW", PTR, PTR, c.c_int, c.c_int, c.c_wchar_p)(None, 0, 0, None)
        self.assertTrue(self.event, c.get_last_error())
        self.addCleanup(bind(kernel, "CloseHandle", c.c_int, PTR), self.event)
        self.wait_event = bind(kernel, "WaitForSingleObject", U32, PTR, U32)

    def copy_texture(self, target, source, region=None, x=0, y=0):
        method(self.commands, 16, None, PTR, U32, U32, U32, PTR, PTR)(
            self.commands, c.byref(target), x, y, 0, c.byref(source),
            None if region is None else c.byref(region),
        )

    def copy_buffer(self, target, source, size):
        method(self.commands, 15, None, PTR, U64, PTR, U64, U64)(self.commands, target, 0, source, 0, size)

    def transition(self, resource, before, after, index=0xFFFFFFFF):
        change = Transition(0, 0, resource, index, before, after)
        self.assertEqual(method(self.commands, 26, U32, U32, PTR)(self.commands, 1, c.byref(change)), 0)

    def submit(self, value):
        self.assertEqual(method(self.commands, 9, HR)(self.commands), 0)
        method(self.queue, 10, None, U32, PTR)(self.queue, 1, (PTR * 1)(self.commands))
        self.assertEqual(method(self.queue, 16, HR, PTR, U64)(self.queue, self.fence, value), 0)

    def finish(self, value):
        self.assertEqual(method(self.fence, 9, HR, U64, PTR)(self.fence, value, self.event), 0)
        self.assertEqual(self.wait_event(self.event, 5000), 0)
        self.assertEqual(method(self.device, 37, HR)(self.device), 0)

    def restart(self):
        self.assertEqual(method(self.allocator, 8, HR)(self.allocator), 0)
        self.assertEqual(method(self.commands, 10, HR, PTR, PTR)(self.commands, self.allocator, None), 0)

    def read(self, resource, size):
        mapped = PTR()
        self.assertEqual(method(resource, 8, HR, U32, PTR, OUT)(
            resource, 0, c.byref(Range(0, size)), c.byref(mapped)), 0)
        try:
            return c.string_at(mapped, size)
        finally:
            method(resource, 9, None, U32, PTR)(resource, 0, c.byref(Range(0, 0)))

    def drop(self, obj):
        self.assertEqual(method(obj, 2, U32)(obj), 0)
        obj.value = None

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

    def root_signature(self, tables=(((2, 1, 0), (0, 2, 0), (1, 1, 0)),), *, flags=0):
        self.assertEqual(c.sizeof(DescriptorRange), 20)
        self.assertEqual(c.sizeof(RootTableParameter), 32)
        arrays = [
            (DescriptorRange * len(table))(*(
                DescriptorRange(kind, count, register, 0, 0xFFFFFFFF) for kind, count, register in table
            ))
            for table in tables
        ]
        parameters = (RootTableParameter * len(arrays))(*(
            RootTableParameter(0, DescriptorTable(len(ranges), c.addressof(ranges)), 0) for ranges in arrays
        ))
        request = VersionedRoot(1, RootDesc(len(parameters), c.addressof(parameters), 0, None, flags))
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

    def test_root_objects_preserve_direct_heap_flags_until_pipeline_validation(self):
        for flags in (0x400, 0x800, 0xC00):
            with self.subTest(flags=flags):
                root = self.root_signature((), flags=flags)
                parent = PTR()
                get_device = method(root, 7, HR, PTR, OUT)
                self.assertEqual(get_device(root, guid(XBOX_DEVICE11), c.byref(parent)), 0)
                self.assertEqual(parent.value, self.device.value)
                method(parent, 2, U32)(parent)

                shader = compile_shader(b"[numthreads(1,1,1)] void main() {}")
                desc = ComputeDesc(root, c.addressof(shader), len(shader) - 1)
                pipeline = method(self.device, 11, HR, PTR, PTR, OUT)
                rejected = PTR(1)
                status = pipeline(self.device, c.byref(desc), guid(PIPELINE), c.byref(rejected))
                self.assertEqual(status, NOT_IMPLEMENTED)
                self.assertIsNone(rejected.value)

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

    def test_null_texture_views_keep_their_dimensions_and_discard_writes(self):
        device = self.device
        shader_dimensions = range(2, 11)
        unordered_dimensions = (2, 3, 4, 5, 8)
        root = self.root_signature((((0, len(shader_dimensions), 0), (1, 1 + len(unordered_dimensions), 0)),))
        shader = compile_shader(NULL_TEXTURE_SHADER)
        desc = ComputeDesc(root, c.addressof(shader), len(shader) - 1)
        program = self.create_object(11, PIPELINE, (PTR,), c.byref(desc))
        result_words = 13
        result_bytes = result_words * 4
        output = self.buffer(result_bytes, 1, 0, flags=4)
        readback = self.buffer(result_bytes, 3, 0x400)
        heap = self.heap(len(shader_dimensions) + len(unordered_dimensions) + 1, True)
        start = method(heap, 10, ADDRESS)(heap)
        create_srv = method(device, 18, None, PTR, PTR, ADDRESS)
        for index, dimension in enumerate(shader_dimensions):
            desc = (U32 * 10)(R32_UINT, dimension, DEFAULT_COMPONENT_MAPPING, 0, 0, 1)
            create_srv(device, None, c.byref(desc), start + index * STRIDE)
        create_uav = method(device, 19, None, PTR, PTR, PTR, ADDRESS)
        uav_start = start + len(shader_dimensions) * STRIDE
        output_view = (U32 * 10)(R32_UINT, BUFFER, 0, 0, result_words)
        create_uav(device, output, None, c.byref(output_view), uav_start)
        for index, dimension in enumerate(unordered_dimensions, start=1):
            desc = (U32 * 10)(R32_UINT, dimension)
            create_uav(device, None, None, c.byref(desc), uav_start + index * STRIDE)
        self.recorder()
        method(self.commands, 25, None, PTR)(self.commands, program)
        method(self.commands, 32, None, U32, PTR)(self.commands, 1, (PTR * 1)(heap))
        method(self.commands, 33, None, PTR)(self.commands, root)
        method(self.commands, 35, None, U32, ADDRESS)(self.commands, 0, start)
        self.transition(output, 0, 8)
        method(self.commands, 14, None, U32, U32, U32)(self.commands, 1, 1, 1)
        self.transition(output, 8, 0x800)
        self.copy_buffer(readback, output, result_bytes)
        self.submit(1)
        self.finish(1)
        self.assertEqual(struct.unpack(f"<{result_words}I", self.read(readback, result_bytes)),
                         (0x12345678,) + (0,) * (result_words - 1))

    def test_shader_reads_copied_cbv_and_srv_and_writes_uav(self):
        self.check_copied_buffer_views(False)

    def test_create_compute_pipeline_x_executes_the_same_shader(self):
        self.check_copied_buffer_views(True, "create")

    def test_reset_x_retains_initial_compute_pipeline(self):
        self.check_copied_buffer_views(True, "reset")

    def check_copied_buffer_views(self, extended, initial=None):
        self.assertEqual(c.sizeof(Transition), 32)
        device = self.device
        root = self.root_signature()
        shader = compile_shader()
        desc = ComputeDesc(root, c.addressof(shader), len(shader) - 1)
        if extended:
            hints = (U32 * 2)(0x20, 0x40)
            program = self.create_object(62, PIPELINE, (PTR, U32, PTR), c.byref(desc), 1, hints)
        else:
            program = self.create_object(11, PIPELINE, (PTR,), c.byref(desc))
        self.assertEqual(program.value % 16, 0)
        self.assertEqual(c.string_at(program.value + 0x10, 32), bytes(32))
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
            c.byref(ListDescX(0, 6, 1, 0)), allocator, program if initial == "create" else None,
        )
        fence = self.create_object(36, FENCE, (U64, U32), 0, 0)
        if initial == "reset":
            self.assertEqual(method(commands, 9, HR)(commands), 0)
            reset_x = method(commands, 139, HR, PTR, PTR, U32)
            self.assertEqual(reset_x(commands, allocator, root, 2), INVALID_ARGUMENT)
            self.assertEqual(reset_x(commands, allocator, program, 2), 0)
        elif initial is None:
            method(commands, 25, None, PTR)(commands, program)
        self.assertEqual(method(program, 2, U32)(program), 0)
        program.value = None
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
        if initial == "reset":
            self.assertEqual(reset_x(commands, allocator, None, 2), 0)
            method(commands, 32, None, U32, PTR)(commands, 1, (PTR * 1)(heap))
            method(commands, 33, None, PTR)(commands, root)
            set_table(commands, 0, high_table)
            self.assert_diagnostic(dispatch, commands, 1, 1, 1)

    def test_textures_keep_every_subresource_while_released_in_flight_and_after_restart(self):
        self.assertEqual(c.sizeof(CopyLocation), 48)
        width, height, layers = 37, 21, 2
        regions, size = [], 0
        for index in range(6 * layers):
            mip = index % 6
            location = placed(None, size, max(1, width >> mip), max(1, height >> mip))
            regions.append(location)
            size = (size + location.pitch * location.height + 511) & ~511
        self.recorder()
        gate = self.create_object(36, FENCE, (U64, U32), 0, 0)
        readback = self.buffer(size, 3, 0x400)
        for turn in (1, 2):
            if turn == 2:
                self.restart()
            payload = bytes((index * 37 + (index >> 8) * 11 + turn) & 0xFF for index in range(size))
            upload = self.buffer(size, 2, 0xAC3)
            self.write_upload(upload, 0, payload)
            texture = self.texture(width, height, 0, R8G8B8A8_UNORM, 0x400, layers=layers)
            reported = BufferDesc()
            method(texture, 10, None, PTR)(texture, c.byref(reported))
            self.assertEqual((reported.dimension, reported.width, reported.height, reported.depth, reported.mips),
                             (TEXTURE2D, width, height, layers, 6))
            for index, region in enumerate(regions):
                region.resource = upload.value
                self.copy_texture(subresource(texture, index), region)
            self.transition(texture, 0x400, 0x800)
            for index, region in enumerate(regions):
                region.resource = readback.value
                self.copy_texture(region, subresource(texture, index))
            self.assertEqual(method(self.queue, 17, HR, PTR, U64)(self.queue, gate, turn), 0)
            self.submit(turn)
            self.drop(texture)
            self.drop(upload)
            self.assertEqual(method(self.fence, 8, U64)(self.fence), turn - 1)
            self.assertEqual(method(gate, 10, HR, U64)(gate, turn), 0)
            self.finish(turn)
            actual = self.read(readback, size)
            for index, region in enumerate(regions):
                for row in range(region.height):
                    start = region.offset + row * region.pitch
                    end = start + region.width * 4
                    self.assertEqual(actual[start:end], payload[start:end], f"subresource {index}, row {row}")

    def test_default_buffer_keeps_contents_between_submissions(self):
        size = 65536 + 256
        payload = bytes((index * 29 + (index >> 8)) & 0xFF for index in range(size))
        upload, readback = self.buffer(size, 2, 0xAC3), self.buffer(size, 3, 0x400)
        retained = self.buffer(size, 1, 0)
        self.write_upload(upload, 0, payload)
        self.recorder()
        self.transition(retained, 0, 0x400)
        self.copy_buffer(retained, upload, size)
        self.transition(retained, 0x400, 0x800)
        self.submit(1)
        self.finish(1)
        self.write_upload(upload, 0, bytes(size))
        self.restart()
        self.copy_buffer(readback, retained, size)
        self.submit(2)
        self.finish(2)
        self.assertEqual(self.read(readback, size), payload)

    def test_texture_copies_and_creation_reject_unsupported_ranges(self):
        self.recorder()
        upload, readback = self.buffer(4096, 2, 0xAC3), self.buffer(4096, 3, 0x400)
        texture = self.texture(8, 4, 1, R8G8B8A8_UNORM, 0x400)
        valid = placed(upload, 0, 8, 4)
        invalid = (
            (subresource(texture, 0), subresource(texture, 0), None, 0),
            (subresource(texture, 0), CopyLocation(texture, 3), None, 0),
            (subresource(texture, 1), valid, None, 0),
            (subresource(texture, 0), placed(upload, 256, 8, 4), None, 0),
            (subresource(texture, 0), placed(upload, 3584, 8, 4), None, 0),
            (subresource(texture, 0), valid, None, 1),
            (subresource(texture, 0), valid, None, 0xFFFFFFFF),
            (subresource(texture, 0), valid, Box(0, 0, 0, 9, 1, 1), 0),
            (subresource(texture, 0), valid, Box(2, 0, 0, 2, 1, 1), 0),
            (placed(readback, 0, 8, 4), valid, None, 0),
            (subresource(upload, 0), valid, None, 0),
        )
        for target, source, region, x in invalid:
            with self.subTest(x=x, offset=source.offset):
                self.assert_diagnostic(self.copy_texture, target, source, region, x)
        self.assert_diagnostic(self.copy_buffer, readback, texture, 4)
        self.assert_diagnostic(self.transition, texture, 0x400, 0x800, 1)
        self.assertEqual(method(texture, 8, HR, U32, PTR, OUT)(texture, 0, None, None), INVALID_ARGUMENT)

        create = method(self.device, 27, HR, PTR, U32, PTR, U32, PTR, PTR, OUT)
        for desc, heap, state, expected in (
            (BufferDesc(TEXTURE2D, 0, 8, 4, 1, 1, 45, 1, 0, 0, 0), 1, 0x400, NOT_IMPLEMENTED),
            (BufferDesc(TEXTURE2D, 0, 8, 4, 1, 1, R8G8B8A8_UNORM, 1, 0, 0, 0), 2, 0xAC3, NOT_IMPLEMENTED),
            (BufferDesc(TEXTURE2D, 0, 0, 4, 1, 1, R8G8B8A8_UNORM, 1, 0, 0, 0), 1, 0, INVALID_ARGUMENT),
            (BufferDesc(TEXTURE2D, 0, 8, 4, 1, 1, R8G8B8A8_UNORM, 1, 0, 0, 0), 1, 8, INVALID_ARGUMENT),
        ):
            rejected = PTR(1)
            self.assertEqual(create(self.device, c.byref(HeapProperties(heap, 0, 0, 1, 1)), 0, c.byref(desc),
                                    state, None, guid(RESOURCE), c.byref(rejected)), expected)
            self.assertIsNone(rejected.value)
        self.copy_texture(subresource(texture, 0), valid, Box(1, 1, 0, 3, 2, 1), 6, 3)
        self.submit(1)
        self.finish(1)

    def test_shader_samples_a_texture_mip_and_writes_a_texture(self):
        self.assertEqual(c.sizeof(SamplerDesc), 52)
        device = self.device
        root = self.root_signature((((0, 1, 0), (1, 1, 0)), ((3, 2, 0),)))
        shader = compile_shader(TEXTURE_SHADER)
        desc = ComputeDesc(root, c.addressof(shader), len(shader) - 1)
        program = self.create_object(11, PIPELINE, (PTR,), c.byref(desc))
        upload, readback = self.buffer(256, 2, 0xAC3), self.buffer(256, 3, 0x400)
        self.write_upload(upload, 0, bytes((9, 40, 9, 255, 9, 200, 9, 255)))
        source = self.texture(4, 2, 2, R8G8B8A8_TYPELESS, 0x400)
        target = self.texture(4, 1, 1, R32_UINT, 8, flags=4)
        views, samplers, staging = self.heap(2, True), self.heap(5, True, 1), self.heap(2, False, 1)
        view_start = method(views, 10, ADDRESS)(views)
        sampler_start = method(samplers, 10, ADDRESS)(samplers) + 3 * SAMPLER_STRIDE
        staging_start = method(staging, 9, ADDRESS)(staging)

        def srv(mip):
            return (U32 * 10)(R8G8B8A8_UNORM, TEXTURE2D_VIEW, GREEN_AS_RED, 0xDEAD, mip, 1)

        create_srv = method(device, 18, None, PTR, PTR, ADDRESS)
        create_srv(device, source, c.byref(srv(1)), view_start)
        uav = (U32 * 10)(R32_UINT, TEXTURE2D_VIEW)
        method(device, 19, None, PTR, PTR, PTR, ADDRESS)(
            device, target, None, c.byref(uav), view_start + STRIDE)
        create_sampler = method(device, 22, None, PTR, ADDRESS)
        limits = (0, 1, 1, (c.c_float * 4)(), 0, 100)
        linear, point = SamplerDesc(0x15, 3, 3, 3, *limits), SamplerDesc(0, 3, 3, 3, *limits)
        create_sampler(device, c.byref(linear), staging_start)
        create_sampler(device, c.byref(point), staging_start + SAMPLER_STRIDE)
        self.assert_diagnostic(create_sampler, device, c.byref(SamplerDesc(0x15, 0, 3, 3, *limits)), staging_start)
        self.assert_diagnostic(create_sampler, device, c.byref(linear), staging_start + 2 * SAMPLER_STRIDE)
        self.assert_diagnostic(create_sampler, device, c.byref(linear), view_start)
        method(device, 24, None, U32, ADDRESS, ADDRESS, U32)(device, 2, sampler_start, staging_start, 1)

        self.recorder()
        commands = self.commands
        self.copy_texture(subresource(source, 1), placed(upload, 0, 2, 1))
        self.transition(source, 0x400, 0x40)
        method(commands, 25, None, PTR)(commands, program)
        method(commands, 33, None, PTR)(commands, root)
        set_heaps = method(commands, 32, None, U32, PTR)
        set_table = method(commands, 35, None, U32, ADDRESS)
        dispatch = method(commands, 14, None, U32, U32, U32)
        set_heaps(commands, 1, (PTR * 1)(views))
        self.assert_diagnostic(set_table, commands, 1, sampler_start)
        self.assert_diagnostic(set_heaps, commands, 2, (PTR * 2)(views, views))
        set_heaps(commands, 2, (PTR * 2)(samplers, views))
        set_table(commands, 0, view_start)
        set_table(commands, 1, sampler_start + SAMPLER_STRIDE)
        self.assert_diagnostic(dispatch, commands, 1, 1, 1)
        set_table(commands, 1, sampler_start)
        create_srv(device, source, c.byref(srv(2)), view_start)
        self.assert_diagnostic(dispatch, commands, 1, 1, 1)
        create_srv(device, source, c.byref(srv(1)), view_start)
        dispatch(commands, 1, 1, 1)
        self.transition(target, 8, 0x800)
        self.copy_texture(placed(readback, 0, 4, 1, R32_UINT), subresource(target, 0))
        self.submit(1)
        self.drop(source)
        self.drop(target)
        self.finish(1)
        self.assertEqual(struct.unpack("<4I", self.read(readback, 16)), (120, 40, 200, 40))

    def test_texture_upload_reads_mapped_guest_memory(self):
        xmem, graphics = self.modules
        kernel = c.WinDLL("kernel32", use_last_error=True)
        self.assertEqual(bind(graphics, "D3D12ConfigureVirtualMemoryX", HR, PTR)(
            c.byref(VirtualConfig(0, 4, 0))), 0)
        page = 1 << 16
        base = bind(xmem, "XMemVirtualAlloc", PTR, PTR, ADDRESS, U32, U64, U32)(None, 4 * page, 0x42000, 7, 1)
        self.assertTrue(base, c.get_last_error())
        map_pages = bind(xmem, "XMemMapPhysicalPages", PTR, PTR, ADDRESS, PTR)
        release = bind(kernel, "VirtualFree", c.c_int, PTR, ADDRESS, U32)

        def cleanup():
            map_pages(base, 1, None)
            release(base, 4 * page, 0x8001)
            self.assertTrue(release(base, 0, 0x8000), c.get_last_error())

        self.addCleanup(cleanup)
        count, pages = ADDRESS(1), (ADDRESS * 1)()
        self.assertTrue(bind(xmem, "XMemAllocatePhysicalPages", c.c_int, U64, PTR, PTR)(
            0, c.byref(count), pages), c.get_last_error())
        self.addCleanup(bind(xmem, "XMemFreePhysicalPages", c.c_int, ADDRESS, PTR), 1, pages)
        self.assertEqual(map_pages(base, 1, pages), base)
        desc = AddressBufferDesc(1, 0, page, 1, 1, 1, 0, 1, 0, 1, 0x20004)
        source = self.create_object(133, RESOURCE, (ADDRESS, PTR, c.c_int32, PTR), base, c.byref(desc), -1, None)
        texture, readback = self.texture(16, 3, 1, R8G8B8A8_UNORM, 0x400), self.buffer(768, 3, 0x400)
        self.recorder()
        self.copy_texture(subresource(texture, 0), placed(source, 1024, 16, 3))
        self.transition(texture, 0x400, 0x800)
        self.copy_texture(placed(readback, 0, 16, 3), subresource(texture, 0))
        payload = bytes((index * 13 + (index >> 8) * 7) & 0xFF for index in range(768))
        c.memmove(base + 1024, payload, len(payload))
        self.submit(1)
        self.finish(1)
        actual = self.read(readback, 768)
        for row in range(3):
            self.assertEqual(actual[row * 256:row * 256 + 64], payload[row * 256:row * 256 + 64])

    def test_texture_copies_follow_format_groups_and_compressed_blocks(self):
        self.recorder()
        upload, readback = self.buffer(4096, 2, 0xAC3), self.buffer(4096, 3, 0x400)
        typed = self.texture(8, 4, 1, R8G8B8A8_UNORM, 0x400)
        typeless = self.texture(8, 4, 1, R8G8B8A8_TYPELESS, 0x400)
        integers = self.texture(8, 4, 1, R32_UINT, 0x400)
        compressed = self.texture(8, 8, 0, BC1_UNORM, 0x400)

        def blocks(offset, width, height):
            return CopyLocation(upload, 1, 0, offset, BC1_UNORM, width, height, 1, 256)

        levels = [blocks(0, 8, 8), blocks(512, 4, 4), blocks(1024, 4, 4), blocks(1536, 4, 4)]
        for target, source, region, x in (
            (subresource(integers, 0), placed(upload, 0, 8, 4), None, 0),
            (subresource(integers, 0), subresource(typed, 0), None, 0),
            (subresource(compressed, 0), blocks(0, 6, 8), None, 0),
            (subresource(compressed, 0), blocks(0, 4, 4), None, 2),
            (subresource(compressed, 0), blocks(0, 8, 8), Box(0, 0, 0, 2, 4, 1), 0),
            (subresource(compressed, 0), placed(upload, 0, 8, 8), None, 0),
        ):
            with self.subTest(source=source.kind, x=x):
                self.assert_diagnostic(self.copy_texture, target, source, region, x)

        payload = bytes((index * 41 + (index >> 8) * 3 + 5) & 0xFF for index in range(2048))
        self.write_upload(upload, 0, payload)
        self.copy_texture(subresource(typed, 0), placed(upload, 0, 8, 4))
        for index, level in enumerate(levels):
            self.copy_texture(subresource(compressed, index), level)
        self.transition(typed, 0x400, 0x800)
        self.copy_texture(subresource(typeless, 0), subresource(typed, 0))
        self.transition(typeless, 0x400, 0x800)
        self.transition(compressed, 0x400, 0x800)
        self.copy_texture(placed(readback, 0, 8, 4), subresource(typeless, 0))
        for index, level in enumerate(levels):
            level.resource, level.offset = readback.value, level.offset + 2048
            self.copy_texture(level, subresource(compressed, index))
        self.submit(1)
        self.finish(1)
        actual = self.read(readback, 4096)
        for row in range(4):
            self.assertEqual(actual[row * 256:row * 256 + 32], payload[row * 256:row * 256 + 32], f"row {row}")
        for index, level in enumerate(levels):
            for row in range(level.height // 4):
                start = level.offset - 2048 + row * 256
                end = start + level.width * 2
                self.assertEqual(actual[start + 2048:end + 2048], payload[start:end], f"mip {index}, row {row}")

    def test_committed_resource3_preserves_guest_metadata_and_clears_after_transition(self):
        self.recorder()
        create = method(self.device, 127, HR, PTR, U32, PTR, U32, PTR, PTR, U32, PTR, PTR, OUT)
        heap = HeapProperties(1, 0, 0, 1, 1)
        desc = AddressBufferDesc(TEXTURE2D, 0, 8, 4, 1, 1, R8G8B8A8_UNORM, 1, 0, 0, 0x300005)
        color = (c.c_float * 4)(64 / 255, 128 / 255, 1, 1)
        clear = ClearValue(R8G8B8A8_UNORM, color)

        def make(layout=3, heap_flags=8, protected=None, count=0, formats=None, expected=0):
            texture = PTR(1)
            packet = c.create_string_buffer(c.sizeof(desc) + 1)
            c.memmove(c.byref(packet, 1), c.byref(desc), c.sizeof(desc))
            status = create(self.device, c.byref(heap), heap_flags, c.byref(packet, 1), layout,
                            c.byref(clear), protected, count, formats, guid(RESOURCE), c.byref(texture))
            self.assertEqual(status, expected)
            if expected:
                self.assertIsNone(texture.value)
                return None
            return self.own(texture)

        texture = make()
        reported = BufferDesc()
        flags = U32()
        method(texture, 10, None, PTR)(texture, c.byref(reported))
        for name, _ in BufferDesc._fields_:
            self.assertEqual(getattr(reported, name), getattr(desc, name), name)
        self.assertEqual(method(texture, 14, HR, PTR, PTR)(texture, None, c.byref(flags)), 0)
        self.assertEqual(flags.value, 8)
        make(layout=12, expected=NOT_IMPLEMENTED)
        make(protected=1, expected=NOT_IMPLEMENTED)
        make(count=1, expected=INVALID_ARGUMENT)
        make(count=1, formats=c.byref(U32(R8G8B8A8_UNORM)), expected=NOT_IMPLEMENTED)
        desc.feedback[0] = 4
        make(expected=NOT_IMPLEMENTED)

        targets = self.heap(1, False, 2)
        start = method(targets, 9, ADDRESS)(targets)
        method(self.device, 20, None, PTR, PTR, ADDRESS)(self.device, texture, None, start)
        self.transition(texture, 8, RENDER_TARGET)
        method(self.commands, 52, None, ADDRESS, PTR, U32, PTR)(self.commands, start, color, 0, None)
        self.transition(texture, RENDER_TARGET, COPY_SOURCE)
        readback = self.buffer(1024, 3, 0x400)
        self.copy_texture(placed(readback, 0, 8, 4), subresource(texture, 0))
        self.submit(1)
        self.finish(1)
        actual = self.read(readback, 1024)
        for row in range(4):
            self.assertEqual(actual[row * 256:row * 256 + 32], bytes((64, 128, 255, 255)) * 8)

    def test_addressed_volume_uav_writes_are_visible_through_a_volume_srv(self):
        import check_xmem as memory

        device = self.device
        memory.XMEM = self.modules[0]
        pages = 8
        base = memory.reserve_graphics(pages)
        frames = memory.physical_frames(pages)
        self.addCleanup(memory.release_placeholder, base, pages)
        self.addCleanup(memory.release_frames, frames)
        self.addCleanup(memory.map_frames, base, pages)
        self.assertEqual(memory.map_frames(base, pages, frames), base)

        rgba16_float, texture3d, texture3d_view = 10, 4, 8
        desc = AddressBufferDesc(texture3d, 0, 33, 33, 33, 1, rgba16_float, 1, 0, 0x105, 0x300004)
        volume = self.create_object(133, RESOURCE, (ADDRESS, PTR, c.c_int32, PTR),
                                    base, c.byref(desc), 3, None)
        reported = BufferDesc()
        method(volume, 10, None, PTR)(volume, c.byref(reported))
        for name, _ in BufferDesc._fields_:
            self.assertEqual(getattr(reported, name), getattr(desc, name), name)
        self.assertEqual(method(volume, 11, U64)(volume), base)

        expected = (1, -2, 0.5, 16, -8, 0.125, 3.5, 9, 0.75, 5, -0.25, 32)
        result_words = len(expected)
        result_bytes = result_words * c.sizeof(U32)
        output = self.buffer(result_bytes, 1, 0, flags=4)
        readback = self.buffer(result_bytes, 3, 0x400)
        views = self.heap(3, True)
        start = method(views, 10, ADDRESS)(views)
        create_uav = method(device, 19, None, PTR, PTR, PTR, ADDRESS)
        create_srv = method(device, 18, None, PTR, PTR, ADDRESS)
        volume_uav = (U32 * 10)(rgba16_float, texture3d_view, 0, 0, 33)
        bad_slice = (U32 * 10)(rgba16_float, texture3d_view, 0, 32, 2)
        volume_srv = (U32 * 10)(rgba16_float, texture3d_view, DEFAULT_COMPONENT_MAPPING, 0, 0, 1)
        output_uav = (U32 * 10)(R32_UINT, BUFFER, 0, 0, result_words)
        create_srv(device, volume, c.byref(volume_srv), start + STRIDE)
        create_uav(device, output, None, c.byref(output_uav), start + 2 * STRIDE)

        write_root = self.root_signature((((1, 1, 0),),))
        read_root = self.root_signature((((0, 1, 0), (1, 1, 0)),))
        write_shader = compile_shader(b"""
            RWTexture3D<float4> volume : register(u0);

            [numthreads(1,1,1)] void main() {
                volume[uint3(0, 0, 0)] = float4(1, -2, 0.5, 16);
                volume[uint3(11, 7, 17)] = float4(-8, 0.125, 3.5, 9);
                volume[uint3(32, 32, 32)] = float4(0.75, 5, -0.25, 32);
            }
        """)
        read_shader = compile_shader(b"""
            Texture3D<float4> volume : register(t0);
            RWBuffer<uint> target : register(u0);

            void capture(uint index, int3 voxel) {
                uint4 bits = asuint(volume.Load(int4(voxel, 0)));
                target[index] = bits.x;
                target[index + 1] = bits.y;
                target[index + 2] = bits.z;
                target[index + 3] = bits.w;
            }

            [numthreads(1,1,1)] void main() {
                capture(0, int3(0, 0, 0));
                capture(4, int3(11, 7, 17));
                capture(8, int3(32, 32, 32));
            }
        """)
        write_desc = ComputeDesc(write_root, c.addressof(write_shader), len(write_shader) - 1)
        read_desc = ComputeDesc(read_root, c.addressof(read_shader), len(read_shader) - 1)
        writer = self.create_object(11, PIPELINE, (PTR,), c.byref(write_desc))
        reader = self.create_object(11, PIPELINE, (PTR,), c.byref(read_desc))

        self.recorder()
        commands = self.commands
        set_program = method(commands, 25, None, PTR)
        set_root = method(commands, 33, None, PTR)
        set_table = method(commands, 35, None, U32, ADDRESS)
        dispatch = method(commands, 14, None, U32, U32, U32)
        method(commands, 32, None, U32, PTR)(commands, 1, (PTR * 1)(views))

        set_program(commands, writer)
        set_root(commands, write_root)
        set_table(commands, 0, start)
        create_uav(device, volume, None, c.byref(bad_slice), start)
        self.assert_diagnostic(dispatch, commands, 1, 1, 1)
        create_uav(device, volume, None, c.byref(volume_uav), start)
        dispatch(commands, 1, 1, 1)

        self.transition(volume, 8, 0x40)
        self.transition(output, 0, 8)
        set_program(commands, reader)
        set_root(commands, read_root)
        set_table(commands, 0, start + STRIDE)
        dispatch(commands, 1, 1, 1)
        self.transition(output, 8, COPY_SOURCE)
        self.copy_buffer(readback, output, result_bytes)
        self.submit(1)
        self.finish(1)
        self.assertEqual(self.read(readback, result_bytes), struct.pack(f"<{result_words}f", *expected))

    def test_addressed_msaa_color_resolves_and_depth_is_readable(self):
        import check_xmem as memory

        device = self.device
        memory.XMEM = self.modules[0]
        base = memory.reserve_graphics(2)
        frames = memory.physical_frames(2)
        self.addCleanup(memory.release_placeholder, base, 2)
        self.addCleanup(memory.release_frames, frames)
        self.addCleanup(memory.map_frames, base, 2)
        self.assertEqual(memory.map_frames(base, 2, frames), base)

        def surface(fmt, flags, address=base):
            desc = AddressBufferDesc(TEXTURE2D, 0, 4, 2, 1, 1, fmt, 4, 0, 0, flags)
            return self.create_object(133, RESOURCE, (ADDRESS, PTR, c.c_int32, PTR),
                                      address, c.byref(desc), 6, None)

        color, depth = surface(R8G8B8A8_UNORM, 1), surface(19, 2)
        self.assertNotEqual(color.value, depth.value)
        for resource, fmt in ((color, R8G8B8A8_UNORM), (depth, 19)):
            self.assertEqual(method(resource, 11, U64)(resource), base)
            reported = BufferDesc()
            method(resource, 10, None, PTR)(resource, c.byref(reported))
            self.assertEqual((reported.format, reported.samples), (fmt, 4))

        color_heap, depth_heap = self.heap(1, False, 2), self.heap(1, False, 3)
        color_slot, depth_slot = [method(heap, 9, ADDRESS)(heap) for heap in (color_heap, depth_heap)]
        method(device, 20, None, PTR, PTR, ADDRESS)(device, color, None, color_slot)
        depth_view = (U32 * 3)(20, 5, 0)
        method(device, 21, None, PTR, PTR, ADDRESS)(device, depth, depth_view, depth_slot)
        views = self.heap(2, True)
        start = method(views, 9, ADDRESS)(views)
        depth_srv = (U32 * 3)(21, 6, DEFAULT_COMPONENT_MAPPING)
        method(device, 18, None, PTR, PTR, ADDRESS)(device, depth, depth_srv, start)
        sampled = self.texture(4, 1, 1, R32_UINT, 8, flags=4)
        output = (U32 * 4)(R32_UINT, TEXTURE2D_VIEW, 0, 0)
        method(device, 19, None, PTR, PTR, PTR, ADDRESS)(device, sampled, None, output, start + STRIDE)
        root = self.root_signature((((0, 1, 0), (1, 1, 0)),))
        shader = compile_shader(b"""
            Texture2DMS<float, 4> source : register(t0);
            RWTexture2D<uint> target : register(u0);
            [numthreads(4,1,1)] void main(uint3 id : SV_DispatchThreadID) {
                target[id.xy] = asuint(source.Load(int2(0, 0), id.x));
            }
        """)
        compute = ComputeDesc(root, c.addressof(shader), len(shader) - 1)
        program = self.create_object(11, PIPELINE, (PTR,), c.byref(compute))
        resolved = self.texture(4, 2, 1, R8G8B8A8_UNORM, 0x1000)
        readback = self.buffer(768, 3, 0x400)

        self.recorder()
        commands = self.commands
        self.transition(color, 0xC0, RENDER_TARGET)
        self.transition(depth, 0xC0, DEPTH_WRITE)
        values = (c.c_float * 4)(64 / 255, 128 / 255, 191 / 255, 1.0)
        method(commands, 52, None, ADDRESS, PTR, U32, PTR)(commands, color_slot, values, 0, None)
        method(commands, 51, None, ADDRESS, U32, c.c_float, c.c_uint8, U32, PTR)(
            commands, depth_slot, 3, 0.375, 0x5D, 0, None)
        self.transition(color, RENDER_TARGET, 0x2000)
        resolve = method(commands, 19, None, PTR, U32, PTR, U32, U32)
        self.assert_diagnostic(resolve, commands, resolved, 1, color, 0, R8G8B8A8_UNORM)
        resolve(commands, resolved, 0, color, 0, R8G8B8A8_UNORM)
        self.transition(resolved, 0x1000, COPY_SOURCE)
        self.copy_texture(placed(readback, 0, 4, 2), subresource(resolved, 0))

        self.transition(depth, DEPTH_WRITE, 0x40)
        method(commands, 25, None, PTR)(commands, program)
        method(commands, 33, None, PTR)(commands, root)
        method(commands, 32, None, U32, PTR)(commands, 1, (PTR * 1)(views))
        method(commands, 35, None, U32, ADDRESS)(commands, 0, method(views, 10, ADDRESS)(views))
        method(commands, 14, None, U32, U32, U32)(commands, 1, 1, 1)
        self.transition(sampled, 8, COPY_SOURCE)
        self.copy_texture(placed(readback, 512, 4, 1, R32_UINT), subresource(sampled, 0))
        self.submit(1)
        self.drop(color)
        self.drop(depth)
        self.finish(1)
        actual = self.read(readback, 768)
        for row in (0, 256):
            self.assertEqual(actual[row:row + 16], bytes((64, 128, 191, 255)) * 4)
        self.assertEqual(struct.unpack_from("<4f", actual, 512), (0.375,) * 4)

    def test_render_and_depth_views_clear_the_selected_texture_regions(self):
        device = self.device
        self.recorder()
        readback = self.buffer(8192, 3, 0x400)
        create = method(device, 27, HR, PTR, U32, PTR, U32, PTR, PTR, OUT)

        def committed(desc, state, clear=None, expected=0):
            texture = PTR(1)
            status = create(device, c.byref(HeapProperties(1, 0, 0, 1, 1)), 0, c.byref(desc), state,
                            None if clear is None else c.byref(clear), guid(RESOURCE), c.byref(texture))
            self.assertEqual(status, expected)
            if expected:
                self.assertIsNone(texture.value)
                return None
            return self.own(texture)

        color = committed(BufferDesc(TEXTURE2D, 0, 8, 4, 2, 2, R8G8B8A8_UNORM, 1, 0, 0, 1), RENDER_TARGET,
                          ClearValue(R8G8B8A8_UNORM, (c.c_float * 4)(0, 0, 0, 1)))
        depth = committed(BufferDesc(TEXTURE2D, 0, 8, 4, 1, 1, D32_FLOAT, 1, 0, 0, 2), DEPTH_WRITE,
                          ClearValue(D32_FLOAT, (c.c_float * 4)(1)))
        short = committed(BufferDesc(TEXTURE2D, 0, 8, 4, 1, 1, R16_TYPELESS, 1, 0, 0, 10), DEPTH_WRITE)
        stale = committed(BufferDesc(TEXTURE2D, 0, 8, 4, 1, 1, R8G8B8A8_UNORM, 1, 0, 0, 1), RENDER_TARGET)
        plain = self.texture(8, 4, 1, R8G8B8A8_UNORM, 0x400)
        for desc, state, clear, expected in (
            (BufferDesc(TEXTURE2D, 0, 8, 4, 1, 1, D32_FLOAT, 1, 0, 0, 6), DEPTH_WRITE, None, NOT_IMPLEMENTED),
            (BufferDesc(TEXTURE2D, 0, 8, 4, 1, 1, R8G8B8A8_UNORM, 1, 0, 0, 1), DEPTH_WRITE, None, INVALID_ARGUMENT),
            (BufferDesc(TEXTURE2D, 0, 8, 4, 1, 1, R8G8B8A8_UNORM, 1, 0, 0, 1), RENDER_TARGET,
             ClearValue(R32_UINT), INVALID_ARGUMENT),
            (BufferDesc(TEXTURE2D, 0, 8, 4, 1, 1, D32_FLOAT, 1, 0, 0, 2), DEPTH_WRITE,
             ClearValue(D32_FLOAT, (c.c_float * 4)(2)), INVALID_ARGUMENT),
            (BufferDesc(TEXTURE2D, 0, 8, 4, 1, 1, R8G8B8A8_UNORM, 1, 0, 0, 0), 0,
             ClearValue(R8G8B8A8_UNORM), INVALID_ARGUMENT),
        ):
            with self.subTest(flags=desc.flags, state=state):
                committed(desc, state, clear, expected)

        targets, depths = self.heap(4, False, 2), self.heap(4, False, 3)
        target_start = method(targets, 9, ADDRESS)(targets)
        depth_start = method(depths, 9, ADDRESS)(depths)
        create_rtv = method(device, 20, None, PTR, PTR, ADDRESS)
        create_dsv = method(device, 21, None, PTR, PTR, ADDRESS)
        create_rtv(device, color, None, target_start)
        create_rtv(device, color, c.byref((U32 * 6)(R8G8B8A8_UNORM, 5, 1, 1, 1, 0)), target_start + TARGET_STRIDE)
        create_rtv(device, stale, None, target_start + 2 * TARGET_STRIDE)
        create_dsv(device, depth, c.byref((U32 * 6)(0, 3, 0, 0)), depth_start)
        create_dsv(device, depth, c.byref((U32 * 6)(D32_FLOAT, 3, 1, 0)), depth_start + TARGET_STRIDE)
        create_dsv(device, short, c.byref((U32 * 6)(D16_UNORM, 3, 0, 0)), depth_start + 2 * TARGET_STRIDE)
        for call, args in (
            (create_rtv, (device, plain, None, target_start + 3 * TARGET_STRIDE)),
            (create_rtv, (device, color, c.byref((U32 * 4)(R8G8B8A8_UNORM, 4, 0, 0)), target_start)),
            (create_rtv, (device, color, c.byref((U32 * 6)(R8G8B8A8_UNORM, 4, 2, 0)), target_start)),
            (create_rtv, (device, color, c.byref((U32 * 6)(R8G8B8A8_UNORM, 5, 0, 1, 2, 0)), target_start)),
            (create_rtv, (device, color, c.byref((U32 * 6)(R32_UINT, 4, 0, 0)), target_start)),
            (create_rtv, (device, color, None, depth_start + 3 * TARGET_STRIDE)),
            (create_rtv, (device, color, None, target_start + 1)),
            (create_dsv, (device, color, None, depth_start + 3 * TARGET_STRIDE)),
            (create_dsv, (device, short, None, depth_start + 3 * TARGET_STRIDE)),
            (create_dsv, (device, depth, None, target_start + 3 * TARGET_STRIDE)),
        ):
            with self.subTest(slot=call is create_dsv, handle=args[-1]):
                self.assert_diagnostic(call, *args)

        clear_rtv = method(self.commands, 52, None, ADDRESS, PTR, U32, PTR)
        clear_dsv = method(self.commands, 51, None, ADDRESS, U32, c.c_float, c.c_uint8, U32, PTR)
        red, green, blue = ((c.c_float * 4)(*rgba) for rgba in ((1, 0, 0, 1), (0, 1, 0, 1), (0, 0, 1, 1)))
        clear_rtv(self.commands, target_start, red, 0, None)
        clear_rtv(self.commands, target_start + TARGET_STRIDE, green, 0, None)
        clear_rtv(self.commands, target_start + TARGET_STRIDE, blue, 1, c.byref(Rect(1, 0, 3, 1)))
        clear_dsv(self.commands, depth_start, 1, 0.25, 0, 0, None)
        clear_dsv(self.commands, depth_start, 1, 0.75, 0, 1, c.byref(Rect(2, 1, 5, 3)))
        clear_dsv(self.commands, depth_start + 2 * TARGET_STRIDE, 1, 1.0, 0, 0, None)
        clear_dsv(self.commands, depth_start + 2 * TARGET_STRIDE, 1, 0.0, 0, 1, c.byref(Rect(0, 0, 8, 1)))
        self.drop(stale)
        for call, args in (
            (clear_rtv, (self.commands, target_start + 2 * TARGET_STRIDE, red, 0, None)),
            (clear_rtv, (self.commands, target_start + TARGET_STRIDE, red, 1, c.byref(Rect(0, 0, 5, 1)))),
            (clear_rtv, (self.commands, target_start + TARGET_STRIDE, red, 1, c.byref(Rect(2, 0, 2, 1)))),
            (clear_rtv, (self.commands, target_start, red, 1, None)),
            (clear_rtv, (self.commands, depth_start, red, 0, None)),
            (clear_dsv, (self.commands, depth_start + TARGET_STRIDE, 1, 0.5, 0, 0, None)),
            (clear_dsv, (self.commands, depth_start, 2, 0.5, 0, 0, None)),
            (clear_dsv, (self.commands, depth_start, 1, 1.5, 0, 0, None)),
            (clear_dsv, (self.commands, target_start, 1, 0.5, 0, 0, None)),
        ):
            with self.subTest(slot=call is clear_dsv, handle=args[1]):
                self.assert_diagnostic(call, *args)

        self.transition(color, RENDER_TARGET, COPY_SOURCE)
        self.transition(depth, DEPTH_WRITE, COPY_SOURCE)
        self.transition(short, DEPTH_WRITE, COPY_SOURCE)
        self.assert_diagnostic(self.copy_texture, placed(readback, 0, 8, 4, D32_FLOAT), subresource(depth, 0),
                               Box(0, 0, 0, 4, 4, 1))
        layouts = (
            (placed(readback, 0, 8, 4), subresource(color, 0)),
            (placed(readback, 1024, 8, 4), subresource(color, 2)),
            (placed(readback, 2048, 4, 2), subresource(color, 3)),
            (placed(readback, 3072, 8, 4, D32_FLOAT), subresource(depth, 0)),
            (CopyLocation(readback, 1, 0, 4096, R16_TYPELESS, 8, 4, 1, 256), subresource(short, 0)),
        )
        for target, source in layouts:
            self.copy_texture(target, source)
        self.submit(1)
        self.drop(color)
        self.drop(depth)
        self.finish(1)
        actual = self.read(readback, 8192)

        def rows(offset, width, height, pixel):
            return [actual[offset + row * 256:offset + row * 256 + width * len(pixel)] for row in range(height)]

        self.assertEqual(rows(0, 8, 4, b"\xff\0\0\xff"), [b"\xff\0\0\xff" * 8] * 4)
        self.assertEqual(rows(1024, 8, 4, b"\xff\0\0\xff"), [b"\xff\0\0\xff" * 8] * 4)
        green_pixel, blue_pixel = b"\0\xff\0\xff", b"\0\0\xff\xff"
        self.assertEqual(rows(2048, 4, 2, green_pixel),
                         [green_pixel + blue_pixel * 2 + green_pixel, green_pixel * 4])
        depths = [struct.unpack("<8f", row) for row in rows(3072, 8, 4, b"\0" * 4)]
        expected = [[0.75 if 2 <= x < 5 and 1 <= y < 3 else 0.25 for x in range(8)] for y in range(4)]
        self.assertEqual([list(row) for row in depths], expected)
        shorts = [struct.unpack("<8H", row) for row in rows(4096, 8, 4, b"\0" * 2)]
        self.assertEqual(shorts, [(0,) * 8] + [(65535,) * 8] * 3)

    def test_console_samplers_match_their_plain_equivalents(self):
        device = self.device
        root = self.root_signature((((0, 1, 0), (1, 1, 0)), ((3, 3, 0),)))
        shader = compile_shader(CONSOLE_SAMPLER_SHADER)
        desc = ComputeDesc(root, c.addressof(shader), len(shader) - 1)
        program = self.create_object(11, PIPELINE, (PTR,), c.byref(desc))
        upload, readback = self.buffer(1024, 2, 0xAC3), self.buffer(256, 3, 0x400)
        self.write_upload(upload, 0, b"".join(bytes((red, 0, 0, 255)) for red in (10, 30, 50, 70)))
        self.write_upload(upload, 256, b"".join(bytes((red, 0, 0, 255)) for red in (10, 30, 50, 70)))
        self.write_upload(upload, 512, b"".join(bytes((red, 0, 0, 255)) for red in (200, 220)))
        source = self.texture(4, 2, 2, R8G8B8A8_UNORM, 0x400)
        target = self.texture(4, 1, 1, R32_UINT, 8, flags=4)
        views, samplers, staging = self.heap(2, True), self.heap(3, True, 1), self.heap(6, False, 1)
        view_start = method(views, 10, ADDRESS)(views)
        sampler_start = method(samplers, 10, ADDRESS)(samplers)
        staging_start = method(staging, 9, ADDRESS)(staging)
        method(device, 18, None, PTR, PTR, ADDRESS)(device, source, None, view_start)
        method(device, 19, None, PTR, PTR, PTR, ADDRESS)(
            device, target, None, c.byref((U32 * 10)(R32_UINT, TEXTURE2D_VIEW)), view_start + STRIDE)
        create_sampler = method(device, 22, None, PTR, ADDRESS)
        create_console = method(device, 61, None, PTR, ADDRESS)
        create_console(device, c.byref(console_sampler(1, 1, 0, maximum=12.0)), staging_start)
        create_sampler(device, c.byref(SamplerDesc(0, 3, 3, 3, 0, 1, 0, (c.c_float * 4)(), 0, 100)),
                       staging_start + SAMPLER_STRIDE)
        create_console(device, c.byref(console_sampler(2, 2, 1, anisotropy=1)), staging_start + 2 * SAMPLER_STRIDE)
        create_console(device, c.byref(console_sampler(1, 1, 2)), staging_start + 3 * SAMPLER_STRIDE)
        create_sampler(device, c.byref(SamplerDesc(0x15, 3, 3, 3, 0, 1, 1, (c.c_float * 4)(), 0, 100)),
                       staging_start + 4 * SAMPLER_STRIDE)
        self.assertEqual(c.string_at(staging_start + 3 * SAMPLER_STRIDE, SAMPLER_STRIDE),
                         c.string_at(staging_start + 4 * SAMPLER_STRIDE, SAMPLER_STRIDE))
        self.assertNotEqual(c.string_at(staging_start, SAMPLER_STRIDE),
                            c.string_at(staging_start + 3 * SAMPLER_STRIDE, SAMPLER_STRIDE))
        not_a_number = console_sampler(1, 1, 2)
        not_a_number[9] = 0x7FC00000
        for words, handle in (
            (console_sampler(4, 1, 2), staging_start),
            (console_sampler(1, 1, 3), staging_start),
            (console_sampler(1, 1, 2, address=0), staging_start),
            (console_sampler(1, 1, 2, compare=9), staging_start),
            (not_a_number, staging_start),
            (console_sampler(1, 1, 2), view_start),
            (console_sampler(1, 1, 2), staging_start + 1),
        ):
            with self.subTest(words=list(words[:4]), handle=handle - staging_start):
                self.assert_diagnostic(create_console, device, c.byref(words), handle)
        self.assert_diagnostic(create_console, device, None, staging_start)
        method(device, 24, None, U32, ADDRESS, ADDRESS, U32)(device, 3, sampler_start, staging_start, 1)

        self.recorder()
        commands = self.commands
        self.copy_texture(subresource(source, 0), placed(upload, 0, 4, 2))
        self.copy_texture(subresource(source, 1), placed(upload, 512, 2, 1))
        self.transition(source, 0x400, 0x40)
        method(commands, 25, None, PTR)(commands, program)
        method(commands, 33, None, PTR)(commands, root)
        method(commands, 32, None, U32, PTR)(commands, 2, (PTR * 2)(views, samplers))
        set_table = method(commands, 35, None, U32, ADDRESS)
        set_table(commands, 0, view_start)
        set_table(commands, 1, sampler_start)
        method(commands, 14, None, U32, U32, U32)(commands, 1, 1, 1)
        self.transition(target, 8, 0x800)
        self.copy_texture(placed(readback, 0, 4, 1, R32_UINT), subresource(target, 0))
        self.submit(1)
        self.finish(1)
        self.assertEqual(struct.unpack("<4I", self.read(readback, 16)), (20, 200, 40, 220))

    def test_sampler_only_root_and_discriminated_uav_barriers(self):
        device = self.device
        root = self.root_signature((((3, 1, 0),),))
        shader = compile_shader(b"[numthreads(1,1,1)] void main() {}")
        desc = ComputeDesc(root, c.addressof(shader), len(shader) - 1)
        program = self.create_object(11, PIPELINE, (PTR,), c.byref(desc))
        samplers = self.heap(1, True, 1)
        start = method(samplers, 10, ADDRESS)(samplers)
        create_sampler = method(device, 22, None, PTR, ADDRESS)
        create_sampler(device, c.byref(SamplerDesc(0, 3, 3, 3, 0, 1, 0, (c.c_float * 4)(), 0, 100)), start)
        initial = c.string_at(start, SAMPLER_STRIDE)
        for invalid in (
            SamplerDesc(0, 3, 3, 3, 0, 1, 0, (c.c_float * 4)(), 2, 1),
            SamplerDesc(0, 4, 3, 3, 0, 1, 0, (c.c_float * 4)(1.5, 0, 0, 1), 0, 100),
        ):
            self.assert_diagnostic(create_sampler, device, c.byref(invalid), start)
            self.assertEqual(c.string_at(start, SAMPLER_STRIDE), initial)

        output = self.buffer(256, 1, 0, flags=4)
        upload = self.buffer(256, 2, 0xAC3)
        self.recorder()
        commands = self.commands
        self.transition(output, 0, 8)
        method(commands, 25, None, PTR)(commands, program)
        method(commands, 33, None, PTR)(commands, root)
        method(commands, 32, None, U32, PTR)(commands, 1, (PTR * 1)(samplers))
        method(commands, 35, None, U32, ADDRESS)(commands, 0, start)
        method(commands, 14, None, U32, U32, U32)(commands, 1, 1, 1)
        barrier = method(commands, 26, U32, U32, PTR)
        self.assert_diagnostic(barrier, commands, 1, c.byref(Transition(2, 0, upload, 0, 0, 0)))
        self.assert_diagnostic(barrier, commands, 1, c.byref(Transition(2, 1, output, 0, 0, 0)))
        self.assertEqual(barrier(commands, 1, c.byref(Transition(2, 0, output, 0xFEEEFEEE, 0xABC, 0xDEF))), 0)
        self.assertEqual(barrier(commands, 1, c.byref(Transition(2, 0, None, 0xFEEEFEEE, 0xABC, 0xDEF))), 0)
        self.submit(1)
        self.finish(1)

    def test_stencil_planes_clear_and_copy_through_reported_footprints(self):
        device = self.device
        self.recorder()
        create = method(device, 27, HR, PTR, U32, PTR, U32, PTR, PTR, OUT)
        footprints = method(device, 38, None, PTR, U32, U32, U64, PTR, PTR, PTR, PTR)

        def committed(desc, state=DEPTH_WRITE):
            texture = PTR()
            self.assertEqual(create(device, c.byref(HeapProperties(1, 0, 0, 1, 1)), 0, c.byref(desc), state,
                                    None, guid(RESOURCE), c.byref(texture)), 0)
            return self.own(texture)

        stencil_desc = BufferDesc(TEXTURE2D, 0, 8, 4, 1, 1, R24G8_TYPELESS, 1, 0, 0, 10)
        stencil = committed(stencil_desc)
        depth = committed(BufferDesc(TEXTURE2D, 0, 8, 4, 1, 1, D32_FLOAT, 1, 0, 0, 2))
        self.assertEqual(create(device, c.byref(HeapProperties(1, 0, 0, 1, 1)), 0,
                                c.byref(BufferDesc(TEXTURE2D, 0, 8, 4, 1, 1, D24_UNORM_S8_UINT, 1, 0, 0, 1)),
                                RENDER_TARGET, None, guid(RESOURCE), c.byref(PTR())), NOT_IMPLEMENTED)

        layouts, rows, sizes, total = (Footprint * 3)(), (U32 * 3)(), (U64 * 3)(), U64()
        footprints(device, c.byref(stencil_desc), 0, 2, 1024, layouts, rows, sizes, c.byref(total))
        self.assertNotEqual(total.value, 0xFFFFFFFFFFFFFFFF)
        for layout in layouts[:2]:
            self.assertEqual((layout.offset % 512, layout.pitch % 256, layout.width, layout.height), (0, 0, 8, 4))
        self.assertGreaterEqual(layouts[0].offset, 1024)
        self.assertNotEqual(layouts[0].format, layouts[1].format)
        self.assertEqual(list(rows[:2]), [4, 4])
        footprints(device, c.byref(stencil_desc), 0, 3, 0, layouts, rows, sizes, c.byref(total))
        self.assertEqual(total.value, 0xFFFFFFFFFFFFFFFF)
        footprints(device, None, 0, 1, 0, None, None, None, c.byref(total))
        self.assertEqual(total.value, 0xFFFFFFFFFFFFFFFF)
        self.assert_diagnostic(footprints, device, c.byref(stencil_desc), 0, 1, 0, None, None, None,
                               c.addressof(total) + 1)
        footprints(device, c.byref(stencil_desc), 0, 2, 0, layouts, rows, sizes, c.byref(total))

        depths = self.heap(4, False, 3)
        start = method(depths, 9, ADDRESS)(depths)
        create_dsv = method(device, 21, None, PTR, PTR, ADDRESS)
        create_dsv(device, stencil, c.byref((U32 * 6)(D24_UNORM_S8_UINT, 3, 0, 0)), start)
        create_dsv(device, stencil, c.byref((U32 * 6)(D24_UNORM_S8_UINT, 3, 2, 0)), start + TARGET_STRIDE)
        create_dsv(device, depth, None, start + 2 * TARGET_STRIDE)
        self.assert_diagnostic(create_dsv, device, depth, c.byref((U32 * 6)(D32_FLOAT, 3, 2, 0)), start)
        self.assert_diagnostic(create_dsv, device, stencil, None, start)
        clear_dsv = method(self.commands, 51, None, ADDRESS, U32, c.c_float, c.c_uint8, U32, PTR)
        clear_dsv(self.commands, start, 3, 0.25, 0x5A, 0, None)
        clear_dsv(self.commands, start, 2, 0.0, 0xC3, 1, c.byref(Rect(2, 1, 5, 3)))
        clear_dsv(self.commands, start + TARGET_STRIDE, 1, 0.75, 0, 1, c.byref(Rect(0, 3, 8, 4)))
        for args in (
            (start + TARGET_STRIDE, 2, 0.0, 1, 0, None),
            (start + 2 * TARGET_STRIDE, 2, 0.0, 1, 0, None),
            (start, 0, 0.0, 0, 0, None),
            (start, 4, 0.0, 0, 0, None),
        ):
            with self.subTest(handle=args[0] - start, flags=args[1]):
                self.assert_diagnostic(clear_dsv, self.commands, *args)

        readback = self.buffer(total.value, 3, 0x400)
        self.transition(stencil, DEPTH_WRITE, COPY_SOURCE)
        self.assert_diagnostic(self.transition, stencil, COPY_SOURCE, 0x40)
        for index, layout in enumerate(layouts[:2]):
            target = CopyLocation(readback, 1, 0, layout.offset, layout.format, layout.width, layout.height,
                                  layout.depth, layout.pitch)
            self.copy_texture(target, subresource(stencil, index))
        swapped = CopyLocation(readback, 1, 0, layouts[1].offset, layouts[0].format, 8, 4, 1, layouts[1].pitch)
        self.assert_diagnostic(self.copy_texture, swapped, subresource(stencil, 1))
        self.assert_diagnostic(self.copy_texture, placed(readback, 0, 8, 4), subresource(stencil, 2))
        self.submit(1)
        self.drop(stencil)
        self.finish(1)
        actual = self.read(readback, total.value)
        depth_rows = [struct.unpack("<8I", actual[layouts[0].offset + row * layouts[0].pitch:][:32]) for row in range(4)]
        for y, row in enumerate(depth_rows):
            expected = round((0.75 if y == 3 else 0.25) * 0xFFFFFF)
            for value in row:
                self.assertLessEqual(abs((value & 0xFFFFFF) - expected), 1, f"depth row {y}")
        stencil_rows = [actual[layouts[1].offset + row * layouts[1].pitch:][:8] for row in range(4)]
        expected_stencil = [bytes(0xC3 if 2 <= x < 5 and 1 <= y < 3 else 0x5A for x in range(8)) for y in range(4)]
        self.assertEqual(stencil_rows, expected_stencil)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("directory", type=Path)
    DIRECTORY = parser.parse_args().directory.resolve(strict=True)
    unittest.main(argv=[__file__], verbosity=2)
