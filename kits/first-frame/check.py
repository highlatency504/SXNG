"""Drive a synthetic first frame through the guest graphics ABI and report the first missing integration step."""

import argparse
from concurrent.futures import ThreadPoolExecutor, TimeoutError
import ctypes as c
from pathlib import Path
import struct
import sys
import time
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "compat-abi"))

import check_views as views  # noqa: E402
from check_abi import HR, PTR, U32, U64, bind  # noqa: E402
from check_device import UNSUPPORTED_SLOT, method  # noqa: E402
from check_gpu_readback import GuestMemory  # noqa: E402
from desktop import capture_client, presentation_window  # noqa: E402

WIDTH, HEIGHT = 64, 40
R8G8B8A8_UNORM = 28
R16G16B16A16_FLOAT = 10
R32G8X24_TYPELESS, D32_FLOAT_S8X24_UINT = 19, 20
R8_UINT = 62
UNORDERED_SWIZZLE = 0x102
COMPUTE_AND_TARGET = 4 | 1
RENDER_TARGET, UNORDERED, COPY_SOURCE, COMMON = 0x4, 0x8, 0x800, 0
QUEUE_PRESENT_SLOT = 32
DEVICE_GRAPHICS_PIPELINE_SLOT = 10
GRAPHICS_PIPELINE_DESC_BYTES = 656
REQUIRE_FRAME = False
REQUIRE_VRS = False
REQUIRE_DEPTH_BOUNDS = False
PATTERN_SHADER = b"""
RWTexture2D<unorm float4> target : register(u0);

[numthreads(8, 8, 1)]
void main(uint3 id : SV_DispatchThreadID)
{
    target[id.xy] = float4((id.x * 4) / 255.0, (id.y * 6) / 255.0, ((id.x ^ id.y) & 63) / 255.0, 1);
}
"""

ADDRESSED_TARGET_SHADER = b"""
RWTexture2D<float4> target : register(u0);

[numthreads(8, 4, 1)]
void main(uint3 id : SV_DispatchThreadID)
{
    target[id.xy] = float4(id.x / 8.0, id.y / 4.0, 0.25, 1.0);
}
"""

ADDRESSED_UINT_SHADER = b"""
RWTexture2D<uint> target : register(u0);

[numthreads(8, 4, 1)]
void main(uint3 id : SV_DispatchThreadID)
{
    target[id.xy] = 0x40u + id.y * 8 + id.x;
}
"""


VERTEX_SHADER = b"""
float4 main(uint id : SV_VertexID) : SV_Position
{
    const float2 positions[] = {
        float2(-0.5, 0.6), float2(0.5, 0.6), float2(-0.5, -0.6)
    };
    return float4(positions[id], 0, 1);
}
"""

PIXEL_SHADER = b"""
cbuffer Tint : register(b0) { float4 color; }
float4 main() : SV_Target0 { return color; }
"""

POSITION_SHADER = b"""
float4 main(float4 position : SV_Position) : SV_Target0
{
    return float4(position.xy * (4.0 / 255.0), 0, 1);
}
"""

RECT_VERTEX_SHADER = b"""
struct Vertex {
    float4 position : SV_Position;
    float2 coordinates : TEXCOORD0;
    nointerpolation uint marker : TEXCOORD1;
};
Vertex main(uint id : SV_VertexID)
{
    const float2 positions[] = {
        float2(-0.5, 0.6), float2(0.5, 0.6), float2(-0.5, -0.6)
    };
    Vertex output;
    output.position = float4(positions[id], 0, 1);
    output.coordinates = (positions[id] * float2(1, -1) + 1) * float2(32, 20);
    output.marker = id + 3;
    return output;
}
"""

RECT_PIXEL_SHADER = b"""
float4 main(float4 position : SV_Position, float2 coordinates : TEXCOORD0,
            nointerpolation uint marker : TEXCOORD1) : SV_Target0
{
    return float4(coordinates * (4.0 / 255.0), marker / 255.0, position.w);
}
"""

STREAM_VERTEX_SHADER = b"""
float4 main(float2 position : POSITION0, float2 offset : TEXCOORD0) : SV_Position
{
    return float4(position + offset, 0, 1);
}
"""


class ShaderBytecode(c.Structure):
    _fields_ = [("data", PTR), ("size", c.c_size_t)]


class StreamOutput(c.Structure):
    _fields_ = [("declarations", PTR), ("entries", U32), ("strides", PTR), ("buffers", U32), ("stream", U32)]


class TargetBlend(c.Structure):
    _fields_ = [(name, U32) for name in (
        "enabled", "logic_enabled", "src", "dest", "operation",
        "src_alpha", "dest_alpha", "operation_alpha", "logic",
    )] + [("mask", c.c_uint8)]


class Blend(c.Structure):
    _fields_ = [("alpha_to_coverage", U32), ("independent", U32), ("targets", TargetBlend * 8)]


class Rasterizer(c.Structure):
    _fields_ = [
        ("fill", U32), ("cull", U32), ("ccw", U32), ("bias", c.c_int32),
        ("clamp", c.c_float), ("slope", c.c_float), ("clip", U32), ("multisample", U32),
        ("antialiased_line", U32), ("forced_samples", U32), ("conservative", U32),
    ]


class StencilOp(c.Structure):
    _fields_ = [(name, U32) for name in ("fail", "depth_fail", "pass_", "function")]


class DepthStencil(c.Structure):
    _fields_ = [
        ("depth", U32), ("write_mask", U32), ("function", U32), ("stencil", U32),
        ("read_mask", c.c_uint8), ("stencil_write_mask", c.c_uint8),
        ("front", StencilOp), ("back", StencilOp),
    ]


class DepthStencil1(c.Structure):
    _fields_ = [("base", DepthStencil), ("depth_bounds", U32)]


class InputLayout(c.Structure):
    _fields_ = [("elements", PTR), ("count", U32)]


class InputElement(c.Structure):
    _fields_ = [
        ("semantic", c.c_char_p), ("index", U32), ("format", U32), ("slot", U32),
        ("offset", U32), ("classification", U32), ("instance_step", U32),
    ]


class VertexView(c.Structure):
    _fields_ = [("address", U64), ("size", U32), ("stride", U32)]


class TargetFormats(c.Structure):
    _fields_ = [("formats", U32 * 8), ("count", U32)]


class Samples(c.Structure):
    _fields_ = [("count", U32), ("quality", U32)]


class GraphicsPipeline(c.Structure):
    _fields_ = [
        ("root", PTR), ("vs", ShaderBytecode), ("ps", ShaderBytecode),
        ("ds", ShaderBytecode), ("hs", ShaderBytecode), ("gs", ShaderBytecode),
        ("output", StreamOutput), ("blend", Blend), ("sample_mask", U32),
        ("rasterizer", Rasterizer), ("depth", DepthStencil), ("input", InputLayout),
        ("strip_cut", U32), ("topology", U32), ("target_count", U32), ("formats", U32 * 8),
        ("depth_format", U32), ("samples", Samples), ("nodes", U32), ("cache", ShaderBytecode),
        ("flags", U32),
    ]


class Viewport(c.Structure):
    _fields_ = [(name, c.c_float) for name in ("x", "y", "width", "height", "near", "far")]


def pipeline_subobject(tag, value):
    body = struct.pack("<I", tag)
    if c.alignment(value) == 8:
        body += bytes(4)
    body += bytes(value)
    return body.ljust((len(body) + 7) & ~7, b"\0")


def triangle_description(root, vertex, pixel):
    desc = GraphicsPipeline()
    desc.root = root
    desc.vs, desc.ps = (ShaderBytecode(c.addressof(blob), len(blob) - 1) for blob in (vertex, pixel))
    desc.blend.targets[0] = TargetBlend(0, 0, 2, 1, 1, 2, 1, 1, 5, 15)
    desc.sample_mask = 0xFFFFFFFF
    desc.rasterizer.fill, desc.rasterizer.cull, desc.rasterizer.clip = 3, 1, 1
    desc.depth = DepthStencil(0, 0, 8, 0, 255, 255, StencilOp(1, 1, 1, 8), StencilOp(1, 1, 1, 8))
    desc.topology = 3
    desc.target_count = 1
    desc.formats[0] = R8G8B8A8_UNORM
    desc.samples.count = 1
    return desc


class Plane(c.Structure):
    _fields_ = [
        ("token", U64), ("count", U32), ("resources", PTR), ("source", PTR),
        ("placement", PTR), ("color_space", U32), ("rest", U32 * 7),
    ]


class BarrierGroup(c.Structure):
    _fields_ = [("kind", U32), ("count", U32), ("records", PTR)]


class TextureBarrier(c.Structure):
    _fields_ = [("sync_before", U32), ("sync_after", U32), ("access_before", U32),
                ("access_after", U32), ("before", U32), ("after", U32), ("texture", PTR),
                ("range", U32 * 6), ("flags", U32)]


class BufferBarrier(c.Structure):
    _fields_ = [("scope", U32 * 4), ("buffer", PTR), ("offset", U64), ("size", U64)]


def pattern(x, y):
    return bytes((x * 4 & 0xFF, y * 6 & 0xFF, (x ^ y) & 63, 255))


class Pending(Exception):
    pass


class FirstFrame(views.DescriptorCompute):
    def guest_frame_texture(self):
        return self.texture(WIDTH, HEIGHT, 1, R8G8B8A8_UNORM, UNORDERED, flags=COMPUTE_AND_TARGET)

    def rows(self, readback, pitch=256):
        data = self.read(readback, pitch * HEIGHT)
        return [data[y * pitch:y * pitch + WIDTH * 4] for y in range(HEIGHT)]

    def probe(self, step, call, *args):
        try:
            return call(*args)
        except OSError as error:
            if error.winerror is not None and error.winerror & 0xFFFFFFFF == UNSUPPORTED_SLOT:
                message = f"{step}: diagnostic 0x{UNSUPPORTED_SLOT:08X}"
                if REQUIRE_FRAME:
                    self.fail(message)
                raise Pending(message) from None
            raise

    def frame_f01_compute_writes_the_frame_texture(self):
        self.compute_pattern()

    def frame_f08_grouped_barriers_preserve_gpu_written_pixels(self):
        self.compute_pattern(grouped=True)

    def frame_f09_grouped_buffer_and_global_barriers_order_copies(self):
        before, after = b"abcdefghijklmnop", b"PONMLKJIHGFEDCBA"
        upload = self.buffer(32, 2, 0xAC3)
        device_buffer = self.buffer(16, 1, COMMON)
        readback = self.buffer(16, 3, 0x400)
        self.write_upload(upload, 0, before + after)
        self.recorder()
        commands = self.commands
        copy = method(commands, 15, None, PTR, U64, PTR, U64, U64)
        barrier = method(commands, 146, None, U32, PTR)
        scope = (U32 * 4)(0x200, 0x200, 0x400, 0x400)
        buffer = BufferBarrier(scope, device_buffer, 0, 15)
        groups = (BarrierGroup * 2)(BarrierGroup(0, 1, c.addressof(scope)),
                                   BarrierGroup(2, 1, c.addressof(buffer)))
        self.assertEqual(c.sizeof(BufferBarrier), 40)
        self.assert_diagnostic(barrier, commands, 2, groups)
        buffer.size = 16
        self.transition(device_buffer, COMMON, 0x400)
        copy(commands, device_buffer, 0, upload, 0, 16)
        self.probe("command list slot 146 memory barriers", barrier, commands, 2, groups)
        copy(commands, device_buffer, 0, upload, 16, 16)
        self.transition(device_buffer, 0x400, COPY_SOURCE)
        copy(commands, readback, 0, device_buffer, 0, 16)
        self.submit(1)
        self.finish(1)
        self.assertEqual(self.read(readback, 16), after)

    def compute_pattern(self, *, grouped=False):
        device = self.device
        root = self.root_signature((((1, 1, 0),),))
        shader = views.compile_shader(PATTERN_SHADER)
        desc = views.ComputeDesc(root, c.addressof(shader), len(shader) - 1)
        program = self.create_object(11, views.PIPELINE, (PTR,), c.byref(desc))
        target = self.guest_frame_texture()
        readback = self.buffer(256 * HEIGHT, 3, 0x400)
        heap = self.heap(1, True)
        start = method(heap, 10, views.ADDRESS)(heap)
        method(device, 19, None, PTR, PTR, PTR, views.ADDRESS)(
            device, target, None, c.byref((U32 * 10)(R8G8B8A8_UNORM, views.TEXTURE2D_VIEW)), start)
        self.recorder()
        commands = self.commands
        method(commands, 25, None, PTR)(commands, program)
        method(commands, 33, None, PTR)(commands, root)
        method(commands, 32, None, U32, PTR)(commands, 1, (PTR * 1)(heap))
        method(commands, 35, None, U32, views.ADDRESS)(commands, 0, start)
        method(commands, 14, None, U32, U32, U32)(commands, WIDTH // 8, HEIGHT // 8, 1)
        if grouped:
            barrier = method(commands, 146, None, U32, PTR)
            whole_resource = (U32 * 6)(0xFFFFFFFF, 0, 0, 0, 0, 0)
            to_target = TextureBarrier(0x1000, 0x40, 0x10, 0x8, 3, 2, target, whole_resource, 0)
            to_read = TextureBarrier(0x40, 0x1200, 0x8, 0x880, 2, 31, target, whole_resource, 0)
            to_copy = TextureBarrier(0x1200, 0x200, 0x880, 0x800, 31, 7, target, whole_resource, 0)
            target_group = BarrierGroup(1, 1, c.addressof(to_target))
            read_groups = (BarrierGroup * 2)(BarrierGroup(1, 1, c.addressof(to_read)),
                                            BarrierGroup(1, 1, c.addressof(to_copy)))
            self.assertEqual((c.sizeof(BarrierGroup), c.sizeof(TextureBarrier)), (16, 64))
            invalid = (BarrierGroup * 2)(target_group, BarrierGroup(99, 0, None))
            self.assert_diagnostic(barrier, commands, 2, invalid)
            self.probe("command list slot 146 texture barriers", barrier, commands, 1, c.byref(target_group))
            render_heap = self.heap(1, False, 2)
            rtv = method(render_heap, 9, views.ADDRESS)(render_heap)
            method(device, 20, None, PTR, PTR, views.ADDRESS)(device, target, None, rtv)
            clear = method(commands, 52, None, views.ADDRESS, PTR, U32, PTR)
            clear(commands, rtv, (c.c_float * 4)(1, 1, 0, 1), 1, c.byref(views.Rect(8, 4, 40, 20)))
            barrier(commands, 2, read_groups)
        else:
            self.transition(target, UNORDERED, COPY_SOURCE)
        self.copy_texture(views.placed(readback, 0, WIDTH, HEIGHT), views.subresource(target, 0))
        self.submit(1)
        self.finish(1)
        expected = [
            b"".join(b"\xff\xff\x00\xff" if grouped and 8 <= x < 40 and 4 <= y < 20 else pattern(x, y)
                     for x in range(WIDTH))
            for y in range(HEIGHT)
        ]
        self.assertEqual(self.rows(readback), expected)

    def frame_f02_render_target_view_clears_the_frame(self):
        device = self.device
        target = self.texture(WIDTH, HEIGHT, 1, R8G8B8A8_UNORM, RENDER_TARGET, flags=COMPUTE_AND_TARGET)
        readback = self.buffer(256 * HEIGHT, 3, 0x400)
        heap = self.heap(1, False, 2)
        start = method(heap, 9, views.ADDRESS)(heap)
        method(device, 20, None, PTR, PTR, views.ADDRESS)(device, target, None, start)
        self.recorder()
        clear = method(self.commands, 52, None, views.ADDRESS, PTR, U32, PTR)
        clear(self.commands, start, (c.c_float * 4)(0, 0, 1, 1), 0, None)
        clear(self.commands, start, (c.c_float * 4)(1, 1, 0, 1), 1, c.byref(views.Rect(8, 4, 40, 20)))
        self.transition(target, RENDER_TARGET, COPY_SOURCE)
        self.copy_texture(views.placed(readback, 0, WIDTH, HEIGHT), views.subresource(target, 0))
        self.submit(1)
        self.finish(1)
        blue, yellow = b"\x00\x00\xff\xff", b"\xff\xff\x00\xff"
        expected = [b"".join(yellow if 8 <= x < 40 and 4 <= y < 20 else blue for x in range(WIDTH))
                    for y in range(HEIGHT)]
        self.assertEqual(self.rows(readback), expected)

    def frame_f03_presentation_module_owns_a_window(self):
        module = c.WinDLL(str(views.DIRECTORY / "sxng_presentation.dll"), winmode=0x8)
        create = bind(module, "SxngWindowCreate", HR, PTR, c.POINTER(PTR), PTR)
        handle = bind(module, "SxngWindowHandle", HR, PTR, c.POINTER(PTR))
        destroy = bind(module, "SxngWindowDestroy", HR, PTR)
        desc = (U32 * 6)(1, WIDTH, HEIGHT, 1, 0, 0)
        window, hwnd = PTR(), PTR()
        self.assertEqual(create(c.byref(desc), c.byref(window), None), 0)
        try:
            self.assertEqual(handle(window, c.byref(hwnd)), 0)
            self.assertTrue(hwnd.value)
        finally:
            self.assertEqual(destroy(window), 0)

    def frame_f04_guest_queue_presents_the_frame(self):
        self.present_frame()

    def frame_f07_present_waits_for_the_frame_suffix(self):
        self.present_frame(split=True)

    def frame_f10_extended_frame_submission_preserves_pixels(self):
        self.present_frame(options=3)

    def frame_f11_addressed_target_preserves_uav_and_render_output(self):
        format_value = R16G16B16A16_FLOAT
        target = self.addressed_target(2560, 1440, format_value, 0, COMPUTE_AND_TARGET)
        self.record_addressed_texture_write(target, format_value, ADDRESSED_TARGET_SHADER)
        render_heap = self.heap(1, False, 2)
        rtv = method(render_heap, 9, views.ADDRESS)(render_heap)
        method(self.device, 20, None, PTR, PTR, views.ADDRESS)(self.device, target, None, rtv)
        self.transition(target, UNORDERED, RENDER_TARGET)
        color = (1.0, 0.0, 0.5, 1.0)
        method(self.commands, 52, None, views.ADDRESS, PTR, U32, PTR)(
            self.commands, rtv, (c.c_float * 4)(*color), 1, c.byref(views.Rect(3, 1, 7, 3)))
        pixels = self.read_addressed_target(target, format_value, RENDER_TARGET)
        for y in range(4):
            for x in range(8):
                offset = y * 256 + x * 8
                expected = color if 3 <= x < 7 and 1 <= y < 3 else (x / 8, y / 4, 0.25, 1.0)
                self.assertEqual(struct.unpack_from("<4e", pixels, offset), expected, (x, y))

    def frame_f12_addressed_uav_only_texture_preserves_uint_output(self):
        target = self.addressed_target(1280, 720, views.R32_UINT, UNORDERED_SWIZZLE, 4)
        self.record_addressed_texture_write(target, views.R32_UINT, ADDRESSED_UINT_SHADER)
        pixels = self.read_addressed_target(target, views.R32_UINT, UNORDERED)
        for y in range(4):
            expected = tuple(0x40 + y * 8 + x for x in range(8))
            self.assertEqual(struct.unpack_from("<8I", pixels, y * 256), expected)

    def frame_f13_addressed_texture_preserves_guest_placement_flags(self):
        target = self.addressed_target(640, 360, R8_UINT, 0, COMPUTE_AND_TARGET,
                                       placement_flags=0xC00000)
        self.record_addressed_texture_write(target, R8_UINT, ADDRESSED_UINT_SHADER)
        pixels = self.read_addressed_target(target, R8_UINT, UNORDERED)
        for y in range(4):
            self.assertEqual(pixels[y * 256:y * 256 + 8], bytes(range(0x40 + y * 8, 0x48 + y * 8)))

    def frame_f14_addressed_depth_stencil_preserves_both_planes(self):
        width, height = 8, 4
        target = self.addressed_target(width, height, R32G8X24_TYPELESS, 0, 2,
                                       placement_flags=0x04800000, initial_layout=6)
        device = self.device
        desc = views.BufferDesc()
        method(target, 10, None, PTR)(target, c.byref(desc))
        layouts, bytes_used = (views.Footprint * 2)(), U64()
        method(device, 38, None, PTR, U32, U32, U64, PTR, PTR, PTR, PTR)(
            device, c.byref(desc), 0, 2, 0, layouts, None, None, c.byref(bytes_used))
        self.assertNotEqual(bytes_used.value, (1 << 64) - 1)

        heap = self.heap(1, False, 3)
        dsv = method(heap, 9, views.ADDRESS)(heap)
        method(device, 21, None, PTR, PTR, views.ADDRESS)(
            device, target, (U32 * 6)(D32_FLOAT_S8X24_UINT, 3, 0, 0), dsv)
        self.recorder()
        self.transition(target, 0xC0, views.DEPTH_WRITE)
        method(self.commands, 51, None, views.ADDRESS, U32, c.c_float, c.c_uint8, U32, PTR)(
            self.commands, dsv, 3, 0.375, 0x5A, 0, None)
        self.transition(target, views.DEPTH_WRITE, COPY_SOURCE)
        readback = self.buffer(bytes_used.value, 3, 0x400)
        for plane, layout in enumerate(layouts):
            location = views.CopyLocation(readback, 1, 0, layout.offset, layout.format,
                                          layout.width, layout.height, layout.depth, layout.pitch)
            self.copy_texture(location, views.subresource(target, plane))
        self.submit(1)
        self.finish(1)
        pixels = self.read(readback, bytes_used.value)
        for y in range(height):
            depth_row, stencil_row = (layout.offset + layout.pitch * y for layout in layouts)
            self.assertEqual(struct.unpack_from("<8f", pixels, depth_row), (0.375,) * width)
            self.assertEqual(pixels[stencil_row:stencil_row + width], b"\x5a" * width)

    def addressed_target(self, width, height, format_value, layout, capabilities, *,
                         placement_flags=0x300000, initial_layout=3):
        guest = GuestMemory(self, private=True, private_bytes=32 << 20)
        flags = placement_flags | capabilities
        desc = views.AddressBufferDesc(views.TEXTURE2D, 0, width, height, 1, 1, format_value,
                                       1, 0, layout, flags)
        target = self.create_object(133, views.RESOURCE, (U64, PTR, U32, PTR),
                                    guest.base, c.byref(desc), initial_layout, None)
        reported = views.BufferDesc()
        method(target, 10, None, PTR)(target, c.byref(reported))
        self.assertEqual((reported.width, reported.height, reported.format, reported.layout, reported.flags),
                         (width, height, format_value, layout, flags))
        self.assertEqual(method(target, 11, U64)(target), guest.base)
        return target

    def record_addressed_texture_write(self, target, format_value, source):
        root = self.root_signature((((1, 1, 0),),))
        shader = views.compile_shader(source)
        pipeline_desc = views.ComputeDesc(root, c.addressof(shader), len(shader) - 1)
        program = self.create_object(11, views.PIPELINE, (PTR,), c.byref(pipeline_desc))
        heap = self.heap(1, True)
        start = method(heap, 10, views.ADDRESS)(heap)
        method(self.device, 19, None, PTR, PTR, PTR, views.ADDRESS)(
            self.device, target, None, (U32 * 10)(format_value, views.TEXTURE2D_VIEW), start)

        self.recorder()
        commands = self.commands
        method(commands, 25, None, PTR)(commands, program)
        method(commands, 33, None, PTR)(commands, root)
        method(commands, 32, None, U32, PTR)(commands, 1, (PTR * 1)(heap))
        method(commands, 35, None, U32, views.ADDRESS)(commands, 0, start)
        method(commands, 14, None, U32, U32, U32)(commands, 1, 1, 1)

    def read_addressed_target(self, target, format_value, state):
        self.transition(target, state, COPY_SOURCE)
        readback = self.buffer(1024, 3, 0x400)
        self.copy_texture(views.placed(readback, 0, 8, 4, format_value), views.subresource(target, 0),
                          views.Box(0, 0, 0, 8, 4, 1))
        self.submit(1)
        self.finish(1)
        return self.read(readback, 1024)

    def present_frame(self, *, split=False, options=0):
        device = self.device
        width, height = 320, 180
        target = self.texture(width, height, 1, R8G8B8A8_UNORM, RENDER_TARGET, flags=COMPUTE_AND_TARGET)
        self.recorder()
        heap = self.heap(1, False, 2)
        start = method(heap, 9, views.ADDRESS)(heap)
        method(device, 20, None, PTR, PTR, views.ADDRESS)(device, target, None, start)
        clear = method(self.commands, 52, None, views.ADDRESS, PTR, U32, PTR)
        clear(self.commands, start, (c.c_float * 4)(0, 0, 1, 1), 0, None)
        gate = None
        if split:
            guest = GuestMemory(self, private=True)
            gate = U64.from_address(guest.address)
            method(self.commands, 74, None, U64, U32, U64, U32)(
                self.commands, guest.address, 7, 1, 1)
        clear(self.commands, start, (c.c_float * 4)(1, 1, 0, 1), 1,
              c.byref(views.Rect(width // 2, 0, width, height)))
        self.transition(target, RENDER_TARGET, COMMON)
        token = U64()
        self.assertEqual(method(device, 80, HR, U32, U32, PTR, U32, c.POINTER(U64))(
            device, 0, 100, None, 0, c.byref(token)), 0)
        self.assertNotEqual(token.value, 0)
        self.assertEqual(method(self.commands, 9, HR)(self.commands), 0)
        execute = method(self.queue, 35, None, U32, PTR, U64, U32)
        lists = (PTR * 1)(self.commands)
        if options != 0:
            self.assert_diagnostic(execute, self.queue, 1, lists, token.value, 4)
        self.probe("queue slot 35 ExecuteCommandListsX", execute, self.queue, 1, lists, token.value, options)
        self.assertEqual(method(self.queue, 16, HR, PTR, U64)(self.queue, self.fence, 1), 0)
        resources = (PTR * 1)(target)
        plane = Plane(token.value, 1, c.addressof(resources))
        self.assertEqual(c.sizeof(Plane), 72)
        present = method(self.queue, QUEUE_PRESENT_SLOT, HR, U32, PTR, PTR)
        arguments = (f"queue slot {QUEUE_PRESENT_SLOT} PresentX", present, self.queue, 1, c.byref(plane), None)
        if gate is None:
            status = self.probe(*arguments)
        else:
            with ThreadPoolExecutor(max_workers=1) as callers:
                presenting = callers.submit(self.probe, *arguments)
                try:
                    with self.assertRaises(TimeoutError):
                        presenting.result(timeout=0.05)
                    self.assertEqual(method(self.fence, 8, U64)(self.fence), 0)
                finally:
                    gate.value = 1
                status = presenting.result(timeout=10)
        self.assertEqual(status, 0)
        self.drop(target)
        self.finish(1)
        window = presentation_window()
        self.assertTrue(window, "guest presentation window")
        expected = b"\xFF\x00\x00" * (width // 2) + b"\x00\xFF\xFF" * (width // 2)
        for _ in range(40):
            captured = capture_client(window)
            if captured is not None:
                w, h, pixels = captured
                if (w, h) == (width, height):
                    colors = bytearray(width * height * 3)
                    for channel in range(3):
                        colors[channel::3] = pixels[channel::4]
                    if colors == expected * height:
                        break
            time.sleep(0.05)
        else:
            self.fail("the present window never showed the expected client pixels")

        self.assertEqual(present(self.queue, 1, None, None) & 0xFFFFFFFF, 0x80004003)
        self.assertEqual(present(self.queue, 2, c.byref(plane), None) & 0xFFFFFFFF, 0x80004001)

    def frame_f05_guest_graphics_pipeline_draws_a_triangle(self):
        self.assertEqual(c.sizeof(GraphicsPipeline), GRAPHICS_PIPELINE_DESC_BYTES)
        empty = GraphicsPipeline()
        create = method(self.device, DEVICE_GRAPHICS_PIPELINE_SLOT, HR, PTR, PTR, c.POINTER(PTR))
        rejected = PTR(1)
        self.assertEqual(create(self.device, c.byref(empty), views.guid(views.PIPELINE),
                                c.byref(rejected)) & 0xFFFFFFFF, 0x80070057)
        self.assertIsNone(rejected.value)
        root = self.root_signature((((2, 1, 0),),))
        vertex = views.compile_shader(VERTEX_SHADER, b"vs_5_1")
        pixel = views.compile_shader(PIXEL_SHADER, b"ps_5_1")
        desc = triangle_description(root, vertex, pixel)
        stream = b"".join(pipeline_subobject(tag, value) for tag, value in (
            (0, root), (1, desc.vs), (2, desc.ps), (8, desc.blend), (9, U32(desc.sample_mask)),
            (10, desc.rasterizer), (11, desc.depth), (14, U32(desc.topology)),
            (15, TargetFormats(desc.formats, 1)), (17, desc.samples),
        ))
        packet = c.create_string_buffer(stream)
        stream_desc = (U64 * 2)(len(stream), c.addressof(packet))

        for slot, request in ((DEVICE_GRAPHICS_PIPELINE_SLOT, desc), (86, stream_desc)):
            with self.subTest(slot=slot):
                self.draw_triangle(slot, request, root)

    def frame_f06_raster_state_survives_a_value_wait(self):
        root = self.root_signature((((2, 1, 0),),))
        vertex = views.compile_shader(VERTEX_SHADER, b"vs_5_1")
        pixel = views.compile_shader(PIXEL_SHADER, b"ps_5_1")
        desc = triangle_description(root, vertex, pixel)
        self.draw_triangle(DEVICE_GRAPHICS_PIPELINE_SLOT, desc, root, split=True, rates=(0,))

    def frame_f15_shading_rate_changes_pixel_frequency(self):
        if not REQUIRE_VRS:
            self.skipTest("requires a variable-rate shading adapter")
        root = self.root_signature((((2, 1, 0),),))
        vertex = views.compile_shader(VERTEX_SHADER, b"vs_5_1")
        pixel = views.compile_shader(POSITION_SHADER, b"ps_5_1")
        desc = triangle_description(root, vertex, pixel)
        baseline = self.draw_triangle(DEVICE_GRAPHICS_PIPELINE_SLOT, desc, root,
                                      rates=(0,), read_positions=True)
        coarse = self.draw_triangle(DEVICE_GRAPHICS_PIPELINE_SLOT, desc, root,
                                    rates=(5,), split=True, read_positions=True)
        restored = self.draw_triangle(DEVICE_GRAPHICS_PIPELINE_SLOT, desc, root,
                                      rates=(5, 0), split=True, read_positions=True)
        self.assertEqual(restored, baseline)
        for y in range(12, 16, 2):
            for x in range(20, 26, 2):
                precise = {baseline[row][column * 4:column * 4 + 4]
                           for row in (y, y + 1) for column in (x, x + 1)}
                reduced = {coarse[row][column * 4:column * 4 + 4]
                           for row in (y, y + 1) for column in (x, x + 1)}
                self.assertEqual(precise, {bytes((4 * col + 2, 4 * row + 2, 0, 255))
                                           for row in (y, y + 1) for col in (x, x + 1)})
                self.assertEqual(len(reduced), 1)
                self.assertEqual(next(iter(reduced))[2:], bytes((0, 255)))

    def frame_f16_depth_bounds_filter_existing_depth(self):
        if not REQUIRE_DEPTH_BOUNDS:
            self.skipTest("requires a depth-bounds adapter")
        root = self.root_signature((((2, 1, 0),),))
        vertex = views.compile_shader(VERTEX_SHADER, b"vs_5_1")
        pixel = views.compile_shader(PIXEL_SHADER, b"ps_5_1")
        desc = triangle_description(root, vertex, pixel)
        desc.depth.depth = 1
        stream = b"".join(pipeline_subobject(tag, value) for tag, value in (
            (0, root), (1, desc.vs), (2, desc.ps), (8, desc.blend), (9, U32(desc.sample_mask)),
            (10, desc.rasterizer), (21, DepthStencil1(desc.depth, 1)), (14, U32(desc.topology)),
            (15, TargetFormats(desc.formats, 1)), (16, U32(views.D32_FLOAT)), (17, desc.samples),
        ))
        packet = c.create_string_buffer(stream)
        request = (U64 * 2)(len(stream), c.addressof(packet))
        for bounds, visible in (
            ((0.2, 0.4), (True, False)), ((0.5, 0.4), (False, False)),
            ((float("nan"), 0.375), (True, False)), ((0, 1), (True, True)),
        ):
            with self.subTest(bounds=bounds):
                self.draw_triangle(86, request, root, split=True, depth_filter=(bounds, visible))

    def frame_f17_rectangle_list_renders_both_halves(self):
        vertex = views.compile_shader(RECT_VERTEX_SHADER, b"vs_5_1")
        pixel = views.compile_shader(RECT_PIXEL_SHADER, b"ps_5_1")
        self.draw_rectangles(vertex, pixel)

    def draw_rectangles(self, vertex, pixel):
        root = self.root_signature((((2, 1, 0),),))
        desc = triangle_description(root, vertex, pixel)
        desc.topology = 19
        stream = b"".join(pipeline_subobject(tag, value) for tag, value in (
            (0, root), (1, desc.vs), (2, desc.ps), (8, desc.blend), (9, U32(desc.sample_mask)),
            (10, desc.rasterizer), (11, desc.depth), (14, U32(desc.topology)),
            (15, TargetFormats(desc.formats, 1)), (17, desc.samples),
        ))
        packet = c.create_string_buffer(stream)
        request = (U64 * 2)(len(stream), c.addressof(packet))
        expected = [
            b"".join(bytes((4 * x + 2, 4 * y + 2, 3, 255)) if 18 <= x < 47 and 9 <= y < 30
                     else b"\x00\x00\xff\xff" for x in range(WIDTH))
            for y in range(HEIGHT)
        ]
        for slot, recipe in ((DEVICE_GRAPHICS_PIPELINE_SLOT, desc), (86, request)):
            with self.subTest(slot=slot):
                actual = self.draw_triangle(slot, recipe, root, split=True, rectangles=True, read_positions=True)
                self.assertEqual(actual, expected)

    def frame_f18_vertex_streams_keep_their_backing(self):
        root = self.root_signature((((2, 1, 0),),), flags=1)
        vertex = views.compile_shader(STREAM_VERTEX_SHADER, b"vs_5_1")
        pixel = views.compile_shader(PIXEL_SHADER, b"ps_5_1")
        desc = triangle_description(root, vertex, pixel)
        elements = (InputElement * 2)(
            InputElement(b"POSITION", 0, 16, 0, 0, 0, 0),
            InputElement(b"TEXCOORD", 0, 16, 1, 0, 0, 0),
        )
        desc.input = InputLayout(c.addressof(elements), len(elements))
        for clear_slot in (False, True):
            with self.subTest(clear_slot=clear_slot):
                self.draw_triangle(DEVICE_GRAPHICS_PIPELINE_SLOT, desc, root, split=True,
                                   vertex_setup=lambda commands: self.bind_vertex_streams(commands, clear_slot))

    def bind_vertex_streams(self, commands, clear_slot):
        positions = self.buffer(24, 2, 0xAC3)
        self.write_upload(positions, 0, struct.pack("<6f", -.5, .6, .5, .6, -.5, -.6))
        position_address = method(positions, 11, U64)(positions)
        guest = GuestMemory(self, private=True)
        c.memmove(guest.address, struct.pack("<6f", *([.5, 0] * 3)), 24)
        bind_vertices = method(commands, 48, None, U32, U32, PTR)
        both = (VertexView * 2)(VertexView(position_address, 24, 8), VertexView(guest.address, 24, 8))
        bind_vertices(commands, 0, 2, both)
        bad = (VertexView * 2)(VertexView(guest.address, 24, 8), VertexView(1, 24, 8))
        self.assert_diagnostic(bind_vertices, commands, 0, 2, bad)
        self.assert_diagnostic(bind_vertices, commands, 31, 2, both)
        self.drop(positions)
        if clear_slot:
            bind_vertices(commands, 1, 1, None)
            return None
        return lambda: c.memset(guest.address, 0, 24)

    def draw_triangle(self, slot, request, root, *, topology=True, split=False, rates=(),
                      read_positions=False, depth_filter=None, rectangles=False, vertex_setup=None):
        device = self.device
        create = method(device, slot, HR, PTR, PTR, c.POINTER(PTR))
        pipeline = PTR(1)
        status = self.probe(f"device pipeline creation slot {slot}",
                            create, device, c.byref(request), views.guid(views.PIPELINE), c.byref(pipeline))
        self.assertEqual(status & 0xFFFFFFFF, 0)
        self.own(pipeline)

        self.recorder()
        commands = self.commands
        target = self.texture(WIDTH, HEIGHT, 1, R8G8B8A8_UNORM, RENDER_TARGET, flags=1)
        render_heap = self.heap(1, False, 2)
        target_handle = views.ADDRESS(method(render_heap, 9, views.ADDRESS)(render_heap))
        method(device, 20, None, PTR, PTR, views.ADDRESS)(device, target, None, target_handle)
        method(commands, 52, None, views.ADDRESS, PTR, U32, PTR)(
            commands, target_handle, (c.c_float * 4)(0, 0, 1, 1), 0, None)
        dsv = None
        visible = (True, True)
        if depth_filter is not None:
            bounds, visible = depth_filter
            depth = self.texture(WIDTH, HEIGHT, 1, views.D32_FLOAT, views.DEPTH_WRITE, flags=2)
            depth_heap = self.heap(1, False, 3)
            dsv = views.ADDRESS(method(depth_heap, 9, views.ADDRESS)(depth_heap))
            method(device, 21, None, PTR, PTR, views.ADDRESS)(
                device, depth, (U32 * 6)(views.D32_FLOAT, 3, 0, 0), dsv)
            clear_depth = method(commands, 51, None, views.ADDRESS, U32, c.c_float, c.c_uint8, U32, PTR)
            clear_depth(commands, dsv, 1, 0.25, 0, 0, None)
            clear_depth(commands, dsv, 1, 0.75, 0, 1, c.byref(views.Rect(WIDTH // 2, 0, WIDTH, HEIGHT)))
            set_bounds = method(commands, 70, None, c.c_float, c.c_float)
            set_bounds(commands, 0, 0.5)
            set_bounds(commands, *bounds)
        method(commands, 50, None, U32, PTR, c.c_int32, PTR)(
            commands, 1, c.byref(target_handle), slot == 86, c.byref(dsv) if dsv is not None else None)

        tint = self.buffer(256, 2, 0xAC3)
        self.write_upload(tint, 0, struct.pack("<4f", 1, 0, 0, 1))
        gpu_address = method(tint, 11, U64)(tint)
        heap = self.heap(1, True)
        cpu = method(heap, 9, views.ADDRESS)(heap)
        gpu = method(heap, 10, views.ADDRESS)(heap)
        view = (U32 * 4)(gpu_address & 0xFFFFFFFF, gpu_address >> 32, 256, 0)
        method(device, 17, None, PTR, views.ADDRESS)(device, c.byref(view), cpu)

        method(commands, 25, None, PTR)(commands, pipeline)
        method(commands, 34, None, PTR)(commands, root)
        method(commands, 32, None, U32, PTR)(commands, 1, (PTR * 1)(heap))
        method(commands, 36, None, U32, views.ADDRESS)(commands, 0, gpu)
        if topology:
            method(commands, 20, None, U32)(commands, 17 if rectangles else 4)
        method(commands, 21, None, U32, PTR)(
            commands, 1, c.byref(Viewport(0, 0, WIDTH, HEIGHT, 0, 1)))
        method(commands, 22, None, U32, PTR)(commands, 1, c.byref(views.Rect(18, 9, 47, 30)))
        for rate in rates:
            combiners = (U32 * 2)(0, 0) if len(rates) == 1 else None
            method(commands, 126, None, U32, PTR)(commands, rate, combiners)
        before_submit = vertex_setup(commands) if vertex_setup is not None else None
        if split:
            if depth_filter is None:
                method(commands, 70, None, c.c_float, c.c_float)(commands, 0, 1)
            depth_order = method(commands, 75, None, U32)
            depth_order(commands, 0)
            with self.assertRaises(OSError) as diagnostic:
                depth_order(commands, 1)
            self.assertEqual(diagnostic.exception.winerror & 0xFFFFFFFF, UNSUPPORTED_SLOT)
            quad_mask = method(commands, 142, None, U64)
            quad_mask(commands, 0xFFFFFFFFFFFFFFFF)
            quad_mask(commands, 0x0001000100010001)
            with self.assertRaises(OSError) as diagnostic:
                quad_mask(commands, 0x0001000100010000)
            self.assertEqual(diagnostic.exception.winerror & 0xFFFFFFFF, UNSUPPORTED_SLOT)
            guest = GuestMemory(self, private=True)
            write = method(commands, 72, None, U64, U64, U32, U32)
            write(commands, guest.address, 1, 0, 0)
            method(commands, 74, None, U64, U32, U64, U32)(commands, guest.address, 7, 1, 1)
        self.issue_triangle(commands)
        self.drop(pipeline)
        self.drop(render_heap)

        readback = self.buffer(256 * HEIGHT, 3, 0x400)
        self.transition(target, RENDER_TARGET, COPY_SOURCE)
        self.copy_texture(views.placed(readback, 0, WIDTH, HEIGHT), views.subresource(target, 0))
        self.drop(target)
        if before_submit is not None:
            before_submit()
        self.submit(1)
        self.finish(1)
        if read_positions:
            return self.rows(readback)
        red, blue = bytes((255, 0, 0, 255)), bytes((0, 0, 255, 255))
        expected = [
            b"".join(red if visible[x >= WIDTH // 2] and 18 <= x < 47 and 9 <= y < 30
                     and 24 * (x + .5 - 16) + 32 * (y + .5 - 8) < 768
                     else blue for x in range(WIDTH))
            for y in range(HEIGHT)
        ]
        self.assertEqual(self.rows(readback), expected)


    def issue_triangle(self, commands):
        method(commands, 12, None, U32, U32, U32, U32)(commands, 3, 1, 0, 0)


class Report(unittest.TextTestResult):
    def addError(self, test, err):
        if err[0] is Pending:
            self.addSkip(test, f"PENDING {err[1]}")
        else:
            super().addError(test, err)


def main():
    global REQUIRE_FRAME, REQUIRE_VRS, REQUIRE_DEPTH_BOUNDS
    parser = argparse.ArgumentParser()
    parser.add_argument("directory", type=Path)
    parser.add_argument("--require-frame", action="store_true")
    parser.add_argument("--require-vrs", action="store_true")
    parser.add_argument("--require-depth-bounds", action="store_true")
    arguments = parser.parse_args()
    views.DIRECTORY = arguments.directory.resolve(strict=True)
    REQUIRE_FRAME = arguments.require_frame
    REQUIRE_VRS = arguments.require_vrs
    REQUIRE_DEPTH_BOUNDS = arguments.require_depth_bounds
    loader = unittest.TestLoader()
    loader.testMethodPrefix = "frame_"
    runner = unittest.TextTestRunner(verbosity=2, resultclass=Report)
    result = runner.run(loader.loadTestsFromTestCase(FirstFrame))
    pending = [reason for _, reason in result.skipped if reason.startswith("PENDING")]
    print(f"first frame: {result.testsRun - len(result.skipped)} phases available, {len(pending)} pending")
    for reason in pending:
        print(f"  {reason}")
    return 0 if result.wasSuccessful() else 1


if __name__ == "__main__":
    raise SystemExit(main())
