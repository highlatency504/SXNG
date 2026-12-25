import argparse
import ctypes as c
from pathlib import Path
import struct
import unittest

import placed_texture as texture
import check_views as graphics
import check_xmem as memory
from check_abi import HR, PTR, U32, U64
from check_device import method
from check_xg import LayoutOut


SHADER = b"""
Texture2D<float> source : register(t0);
RWTexture2D<uint> target : register(u0);

[numthreads(8, 8, 1)]
void main(uint3 id : SV_DispatchThreadID)
{
    target[id.xy] = uint(round(source.Load(int3(id.xy, 0)) * 255));
}
"""

VOLUME_SHADER = b"""
Texture3D<float4> source : register(t0);
RWTexture2D<uint> target : register(u0);

[numthreads(1, 1, 1)]
void main(uint3 id : SV_DispatchThreadID)
{
    uint width, height, depth;
    source.GetDimensions(width, height, depth);
    target[uint2(id.x, id.y + height * id.z)] = uint(round(source.Load(int4(id, 0)).r * 255));
}
"""

VOLUME_MIP_SHADER = b"""
Texture3D<float4> source : register(t0);
RWTexture2D<uint> target : register(u0);

[numthreads(1, 1, 1)]
void main(uint3 id : SV_DispatchThreadID)
{
    uint width, height, depth, levels;
    source.GetDimensions(id.x, width, height, depth, levels);
    uint red = uint(round(source.Load(int4(width - 1, height - 1, depth - 1, id.x)).r * 255));
    target[id.xy] = (levels << 24) | (depth << 16) | (width << 8) | red;
}
"""

CUBE_SHADER = b"""
#ifdef CUBE_ARRAY
TextureCubeArray<float4> source : register(t0);
#else
TextureCube<float4> source : register(t0);
#endif
SamplerState point_sampler : register(s0);
RWTexture2D<uint> target : register(u0);

[numthreads(1, 1, 1)]
void main(uint3 id : SV_DispatchThreadID)
{
    uint width, height, levels;
    uint cubes = 0;
#ifdef CUBE_ARRAY
    source.GetDimensions(0, width, height, cubes, levels);
#else
    source.GetDimensions(0, width, height, levels);
#endif
    float u = 2.0 * (id.x % width + 0.5) / width - 1.0;
    float v = 2.0 * (id.y + 0.5) / height - 1.0;
    float3 direction[6] = {
        float3(1, -v, -u), float3(-1, -v, u),
        float3(u, 1, v), float3(u, -1, -v),
        float3(u, -v, 1), float3(-u, -v, -1)
    };
    float3 face = direction[(id.x / width) % 6];
#ifdef CUBE_ARRAY
    float red = source.SampleLevel(point_sampler, float4(face, id.x / (width * 6)), 0).r;
#else
    float red = source.SampleLevel(point_sampler, face, 0).r;
#endif
    target[id.xy] = (cubes << 16) | uint(round(red * 255));
}
"""

ARRAY_SHADER = b"""
Texture2DArray<float4> source : register(t0);
RWTexture2D<uint> target : register(u0);

[numthreads(1, 1, 1)]
void main(uint3 id : SV_DispatchThreadID)
{
    uint width, height, layers;
    source.GetDimensions(width, height, layers);
    uint red = uint(round(source.Load(int4(id, 0)).r * 255));
    target[uint2(id.x, id.y + height * id.z)] = (layers << 16) | red;
}
"""

ARRAY_MIP_SHADER = b"""
Texture2DArray<float4> source : register(t0);
RWTexture2D<uint> target : register(u0);

[numthreads(1, 1, 1)]
void main(uint3 id : SV_DispatchThreadID)
{
    uint width, height, layers, levels;
    source.GetDimensions(id.x, width, height, layers, levels);
    uint red = uint(round(source.Load(int4(width - 1, height - 1, id.y, id.x)).r * 255));
    target[id.xy] = (layers << 24) | (levels << 16) | (width << 8) | red;
}
"""

LINE_SHADER = b"""
#ifdef REFERENCE_2D
Texture2D<float4> source : register(t0);
#else
Texture1D<float4> source : register(t0);
#endif
RWTexture2D<uint> target : register(u0);

[numthreads(1, 1, 1)]
void main(uint3 id : SV_DispatchThreadID)
{
#ifdef REFERENCE_2D
    float red = source.Load(int3(id.xy, 0)).r;
#else
    float red = source.Load(int2(id.x, 0)).r;
#endif
    target[id.xy] = uint(round(red * 65535));
}
"""

MIP_SHADER = b"""
Texture2D<float> source : register(t0);
RWTexture2D<uint> target : register(u0);

[numthreads(1, 1, 1)]
void main(uint3 id : SV_DispatchThreadID)
{
    uint width, height, levels;
    source.GetDimensions(id.x, width, height, levels);
    target[id.xy] = uint(source.Load(int3(width - 1, height - 1, id.x)));
}
"""


def layer_red(layer, x, y, mip=0):
    return (layer * 43 + x * 17 + y * 31 + mip * 61 + 7) & 255


class PlacedTextureCheck(graphics.DescriptorCompute):
    def test_addressed_resource_samples_each_mip_after_page_replacement(self):
        self.check_mip_chain(placed=False)

    def test_placed_srv_samples_each_mip_after_page_replacement(self):
        self.check_mip_chain(placed=True)

    def test_placed_srv_samples_selected_mips(self):
        self.check_mip_chain(placed=True, first=2, levels=3)

    def check_mip_chain(self, *, placed, first=0, levels=7):
        r32_float = 41
        layout_linear = 0x100
        mips = 7
        width, height = 128, 72
        desc = graphics.AddressBufferDesc(
            graphics.TEXTURE2D, 0 if placed else 4096, width, height, 1, mips, r32_float, 1, 0,
            layout_linear, texture.PLACEMENT_HINTS,
        )
        xg = c.WinDLL(str(graphics.DIRECTORY / "xg_xs.dll"))
        make = graphics.bind(xg, "XGCreateTextureComputer", HR, PTR, graphics.OUT)
        plan = PTR()
        self.assertEqual(make(c.byref(desc), c.byref(plan)), 0)
        self.addCleanup(method(plan, 1, U32), plan)
        layout = LayoutOut()
        self.assertEqual(method(plan, 2, HR, PTR)(plan, c.byref(layout)), 0)
        memory.XMEM = self.modules[0]
        pages = (layout.size + memory.PAGE_BYTES - 1) // memory.PAGE_BYTES
        base = memory.reserve_graphics(pages)
        frames = memory.physical_frames(2 * pages)
        self.addCleanup(memory.release_placeholder, base, pages)
        self.addCleanup(memory.release_frames, frames)
        self.addCleanup(memory.map_frames, base, pages)
        tile = method(plan, 8, HR, PTR, U32, U32, PTR, U32, U32)

        def fill(generation):
            start = generation * pages
            selected = (memory.SIZE_T * pages)(*frames[start:start + pages])
            self.assertEqual(memory.map_frames(base, pages, selected), base)
            expected = []
            for mip in range(mips):
                w, h = max(1, width >> mip), max(1, height >> mip)
                origin = 10000 * generation + 1000 * (mip + 1)
                values = (c.c_float * (w * h))(*(origin + x + 3 * y for y in range(h) for x in range(w)))
                self.assertEqual(tile(plan, base, 0, mip, values, w * 4, w * h * 4), 0)
                expected.append(origin + w - 1 + 3 * (h - 1))
            return tuple(expected[first:first + levels])

        expected = fill(0)
        device = self.device
        views = self.heap(2, True)
        views_start = method(views, 9, graphics.ADDRESS)(views)
        views_gpu = method(views, 10, graphics.ADDRESS)(views)
        if placed:
            srv = c.create_string_buffer(struct.pack(
                "<10IQ", r32_float, graphics.TEXTURE2D_VIEW, texture.DEFAULT_COMPONENT_MAPPING,
                0, first, levels, 0, 0, 0, 0, base,
            ))
            create = method(device, 70, None, PTR, PTR, graphics.ADDRESS)
            create(device, c.byref(desc), srv, views_start)
            struct.pack_into("<I", srv, 20, mips + 1)
            self.assert_diagnostic(create, device, c.byref(desc), srv, views_start)
        else:
            source = self.create_object(133, graphics.RESOURCE, (graphics.ADDRESS, PTR, c.c_int32, PTR),
                                        base, c.byref(desc), 6, None)
            self.assertEqual(method(source, 11, U64)(source), base)
            method(device, 18, None, PTR, PTR, graphics.ADDRESS)(device, source, None, views_start)
        target = self.texture(levels, 1, 1, graphics.R32_UINT, 8, flags=4)
        readback = self.buffer(256, 3, 0x400)
        uav = (U32 * 10)(graphics.R32_UINT, graphics.TEXTURE2D_VIEW)
        method(device, 19, None, PTR, PTR, PTR, graphics.ADDRESS)(
            device, target, None, c.byref(uav), views_start + graphics.STRIDE)
        root = self.root_signature((((0, 1, 0), (1, 1, 0)),))
        shader = graphics.compile_shader(MIP_SHADER)
        compute = graphics.ComputeDesc(root, c.addressof(shader), len(shader) - 1)
        program = self.create_object(11, graphics.PIPELINE, (PTR,), c.byref(compute))
        self.recorder()
        commands = self.commands
        method(commands, 131, None, U32, U32, U64, U64)(commands, 0xC280, 0x20000, 0, 0x0000FFFFFFFFFF00)
        method(commands, 25, None, PTR)(commands, program)
        method(commands, 33, None, PTR)(commands, root)
        method(commands, 32, None, U32, PTR)(commands, 1, (PTR * 1)(views))
        method(commands, 35, None, U32, graphics.ADDRESS)(commands, 0, views_gpu)
        method(commands, 14, None, U32, U32, U32)(commands, levels, 1, 1)
        self.transition(target, 8, 0x800)
        self.copy_texture(graphics.placed(readback, 0, levels, 1, graphics.R32_UINT),
                          graphics.subresource(target, 0))
        self.transition(target, 0x800, 8)
        self.submit(1)
        self.finish(1)
        self.assertEqual(struct.unpack_from(f"<{levels}I", self.read(readback, 256)), expected)

        expected = fill(1)
        method(self.queue, 10, None, U32, PTR)(self.queue, 1, (PTR * 1)(commands))
        self.assertEqual(method(self.queue, 16, HR, PTR, U64)(self.queue, self.fence, 2), 0)
        self.finish(2)
        self.assertEqual(struct.unpack_from(f"<{levels}I", self.read(readback, 256)), expected)

    def tile_subresources(self, desc):
        xg = c.WinDLL(str(graphics.DIRECTORY / "xg_xs.dll"))
        make = graphics.bind(xg, "XGCreateTextureComputer", HR, PTR, graphics.OUT)
        plan = PTR()
        self.assertEqual(make(c.byref(desc), c.byref(plan)), 0)
        self.addCleanup(method(plan, 1, U32), plan)
        layout = LayoutOut()
        self.assertEqual(method(plan, 2, HR, PTR)(plan, c.byref(layout)), 0)

        memory.XMEM = self.modules[0]
        pages = (layout.size + memory.PAGE_BYTES - 1) // memory.PAGE_BYTES
        base = memory.reserve_graphics(pages)
        frames = memory.physical_frames(pages)
        self.addCleanup(memory.release_placeholder, base, pages)
        self.addCleanup(memory.release_frames, frames)
        self.addCleanup(memory.map_frames, base, pages)
        self.assertEqual(memory.map_frames(base, pages, frames), base)
        tile = method(plan, 8, HR, PTR, U32, U32, PTR, U32, U32)

        volume = desc.dimension == 4
        for layer in range(1 if volume else desc.array):
            for mip in range(desc.mips):
                width, height = max(1, desc.width >> mip), max(1, desc.height >> mip)
                depth = max(1, desc.array >> mip) if volume else 1
                linear = bytes(channel for z in range(depth) for y in range(height) for x in range(width)
                               for channel in (layer_red(layer + z, x, y, mip), 0, 0, 255))
                subresource = layer * desc.mips + mip
                self.assertEqual(tile(plan, base, 0, subresource, c.create_string_buffer(linear),
                                      width * 4, width * height * 4), 0)
        return base

    def test_shader_samples_a_single_texel_on_each_cube_face(self):
        self.check_cube(1)

    def test_shader_samples_every_texel_on_each_cube_face(self):
        self.check_cube(9)

    def test_shader_samples_two_full_cubes_from_an_array(self):
        self.check_cube(1, layers=12, cubes=2)

    def test_shader_samples_cubes_after_the_first_six_guest_faces(self):
        self.check_cube(5, layers=18, first=6, cubes=2)

    def check_cube(self, side, layers=6, first=0, cubes=None):
        desc = texture.resource()
        desc.width, desc.height, desc.array = side, side, layers
        desc.format = graphics.R8G8B8A8_UNORM
        base = self.tile_subresources(desc)
        device = self.device
        views, samplers = self.heap(2, True), self.heap(1, True, 1)
        view_start = method(views, 9, graphics.ADDRESS)(views)
        sampler_start = method(samplers, 9, graphics.ADDRESS)(samplers)
        create = method(device, 70, None, PTR, PTR, graphics.ADDRESS)
        if cubes is None:
            srv = c.create_string_buffer(struct.pack(
                "<10IQ", desc.format, 9, texture.DEFAULT_COMPONENT_MAPPING, 0,
                0, 1, 0, 0xCDCDCDCD, 0xCDCDCDCD, 0, base))
        else:
            srv = c.create_string_buffer(struct.pack(
                "<10IQ", desc.format, 10, texture.DEFAULT_COMPONENT_MAPPING, 0,
                0, 1, first, cubes, 0, 0, base))
        create(device, c.byref(desc), srv, view_start)
        declared = c.string_at(view_start, graphics.STRIDE)
        for invalid_layers, invalid_height in ((first + 6 * (cubes or 1) - 1, side), (layers, side + 1)):
            desc.array, desc.height = invalid_layers, invalid_height
            self.assert_diagnostic(create, device, c.byref(desc), srv, view_start)
            self.assertEqual(c.string_at(view_start, graphics.STRIDE), declared)
        sampler = graphics.SamplerDesc(0, 3, 3, 3, 0, 1, 0, (c.c_float * 4)(), 0, 100)
        method(device, 22, None, PTR, graphics.ADDRESS)(device, c.byref(sampler), sampler_start)

        faces = 6 * (cubes or 1)
        width = side * faces
        target = self.texture(width, side, 1, graphics.R32_UINT, 8, flags=4)
        readback = self.buffer(256 * side, 3, 0x400)
        uav = (U32 * 10)(graphics.R32_UINT, graphics.TEXTURE2D_VIEW)
        method(device, 19, None, PTR, PTR, PTR, graphics.ADDRESS)(
            device, target, None, c.byref(uav), view_start + graphics.STRIDE)
        root = self.root_signature((((0, 1, 0), (1, 1, 0)), ((3, 1, 0),)))
        shader_source = CUBE_SHADER if cubes is None else b"#define CUBE_ARRAY\n" + CUBE_SHADER
        shader = graphics.compile_shader(shader_source)
        compute = graphics.ComputeDesc(root, c.addressof(shader), len(shader) - 1)
        program = self.create_object(11, graphics.PIPELINE, (PTR,), c.byref(compute))
        self.recorder()
        commands = self.commands
        method(commands, 25, None, PTR)(commands, program)
        method(commands, 33, None, PTR)(commands, root)
        method(commands, 32, None, U32, PTR)(commands, 2, (PTR * 2)(views, samplers))
        table = method(commands, 35, None, U32, graphics.ADDRESS)
        table(commands, 0, method(views, 10, graphics.ADDRESS)(views))
        table(commands, 1, method(samplers, 10, graphics.ADDRESS)(samplers))
        method(commands, 14, None, U32, U32, U32)(commands, width, side, 1)
        self.transition(target, 8, 0x800)
        self.copy_texture(
            graphics.placed(readback, 0, width, side, graphics.R32_UINT),
            graphics.subresource(target, 0),
        )
        self.submit(1)
        self.finish(1)
        data = self.read(readback, 256 * side)
        actual = tuple(struct.unpack_from(f"<{width}I", data, y * 256) for y in range(side))
        expected = tuple(
            tuple(((cubes or 0) << 16) | layer_red(face, x, y)
                  for face in range(first, first + faces) for x in range(side))
            for y in range(side)
        )
        self.assertEqual(actual, expected)

    def test_shader_reads_a_six_layer_placed_array(self):
        self.check_array(1, 1, layers=6, first=0, selected=6)

    def test_shader_reads_the_selected_layers_of_a_larger_placed_array(self):
        self.check_array(13, 9, layers=13, first=4, selected=8)

    def test_a_single_selected_layer_remains_an_array_view(self):
        self.check_array(3, 5, layers=4, first=2, selected=1)

    def test_shader_reads_linear_placed_srgb_texture_1d(self):
        desc = texture.resource()
        desc.dimension, desc.width, desc.height = 2, 256, 1
        desc.format, desc.layout = 29, 0x100
        base = self.tile_subresources(desc)
        views = self.heap(2, True)
        start = method(views, 9, graphics.ADDRESS)(views)
        srv = c.create_string_buffer(struct.pack(
            "<10IQ", desc.format, 2, texture.DEFAULT_COMPONENT_MAPPING, 0,
            0, 1, 0, 0xCDCDCDCD, 0xCDCDCDCD, 0xCDCDCDCD, base))
        create = method(self.device, 70, None, PTR, PTR, graphics.ADDRESS)
        create(self.device, c.byref(desc), srv, start)
        declared = c.string_at(start, graphics.STRIDE)
        desc.height = 2
        self.assert_diagnostic(create, self.device, c.byref(desc), srv, start)
        self.assertEqual(c.string_at(start, graphics.STRIDE), declared)

        self.recorder()
        (actual,) = self.read_with_compute(views, LINE_SHADER, (256, 1, 1), (256, 1))

        reference = self.texture(256, 1, 1, desc.format, 0x400)
        upload = self.buffer(1024, 2, 0xAC3)
        data = bytes(channel for x in range(256) for channel in (layer_red(0, x, 0), 0, 0, 255))
        self.write_upload(upload, 0, data)
        native_views = self.heap(2, True)
        native_start = method(native_views, 9, graphics.ADDRESS)(native_views)
        method(self.device, 18, None, PTR, PTR, graphics.ADDRESS)(
            self.device, reference, None, native_start)
        self.recorder()
        self.copy_texture(graphics.subresource(reference, 0),
                          graphics.placed(upload, 0, 256, 1, desc.format))
        self.transition(reference, 0x400, 0x40)
        reference_shader = b"#define REFERENCE_2D\n" + LINE_SHADER
        (expected,) = self.read_with_compute(native_views, reference_shader, (256, 1, 1), (256, 1))
        self.assertEqual(len(set(expected)), 256)
        self.assertEqual(actual, expected)

    def check_array(self, width, height, layers, first, selected):
        desc = texture.resource()
        desc.width, desc.height, desc.array = width, height, layers
        desc.format = graphics.R8G8B8A8_UNORM
        base = self.tile_subresources(desc)
        device = self.device
        staging, views = self.heap(1, False), self.heap(2, True)
        source = method(staging, 9, graphics.ADDRESS)(staging)
        destination = method(views, 9, graphics.ADDRESS)(views)
        create = method(device, 70, None, PTR, PTR, graphics.ADDRESS)

        def srv(layer, count):
            return c.create_string_buffer(struct.pack(
                "<10IQ", desc.format, 5, texture.DEFAULT_COMPONENT_MAPPING, 0,
                0, 1, layer, count, 0, 0, base))

        create(device, c.byref(desc), srv(first, selected), source)
        before = c.string_at(source, graphics.STRIDE)
        for layer, count in ((first, 0), (layers - 1, 2), (0xFFFFFFFF, 1), (0, 0xFFFFFFFF)):
            self.assert_diagnostic(create, device, c.byref(desc), srv(layer, count), source)
            self.assertEqual(c.string_at(source, graphics.STRIDE), before)
        method(device, 24, None, U32, graphics.ADDRESS, graphics.ADDRESS, U32)(
            device, 1, destination, source, 0)
        self.drop(staging)

        self.recorder()
        actual = self.read_with_compute(views, ARRAY_SHADER, (width, height, selected),
                                        (width, height * selected))
        expected = tuple(
            tuple((selected << 16) | layer_red(layer, x, y) for x in range(width))
            for layer in range(first, first + selected) for y in range(height)
        )
        self.assertEqual(actual, expected)

    def test_shader_reads_selected_layers_and_mips_of_a_placed_array(self):
        desc = texture.resource()
        desc.width, desc.height, desc.array, desc.mips = 32, 16, 5, 4
        desc.format = graphics.R8G8B8A8_UNORM
        base = self.tile_subresources(desc)
        first_layer, layers = 1, 3
        first_mip, levels = 1, 2
        device = self.device
        staging, views = self.heap(1, False), self.heap(2, True)
        source = method(staging, 9, graphics.ADDRESS)(staging)
        destination = method(views, 9, graphics.ADDRESS)(views)
        create = method(device, 70, None, PTR, PTR, graphics.ADDRESS)

        def srv(mip, count):
            return c.create_string_buffer(struct.pack(
                "<10IQ", desc.format, 5, texture.DEFAULT_COMPONENT_MAPPING, 0,
                mip, count, first_layer, layers, 0, 0, base))

        create(device, c.byref(desc), srv(first_mip, levels), source)
        before = c.string_at(source, graphics.STRIDE)
        self.assert_diagnostic(create, device, c.byref(desc), srv(3, 2), source)
        self.assertEqual(c.string_at(source, graphics.STRIDE), before)
        method(device, 24, None, U32, graphics.ADDRESS, graphics.ADDRESS, U32)(
            device, 1, destination, source, 0)
        self.drop(staging)

        self.recorder()
        actual = self.read_with_compute(views, ARRAY_MIP_SHADER, (levels, layers, 1),
                                        (levels, layers))

        def expected_value(layer, mip):
            width, height = desc.width >> mip, desc.height >> mip
            return ((layers << 24) | (levels << 16) | (width << 8)
                    | layer_red(layer, width - 1, height - 1, mip))

        expected = tuple(
            tuple(expected_value(layer, mip) for mip in range(first_mip, first_mip + levels))
            for layer in range(first_layer, first_layer + layers)
        )
        self.assertEqual(actual, expected)

    def read_with_compute(self, views, source, dispatch, extent):
        width, rows = extent
        row_pitch = (width * 4 + 255) & ~255
        destination = method(views, 9, graphics.ADDRESS)(views)
        target = self.texture(width, rows, 1, graphics.R32_UINT, 8, flags=4)
        readback = self.buffer(row_pitch * rows, 3, 0x400)
        uav = (U32 * 10)(graphics.R32_UINT, graphics.TEXTURE2D_VIEW)
        method(self.device, 19, None, PTR, PTR, PTR, graphics.ADDRESS)(
            self.device, target, None, c.byref(uav), destination + graphics.STRIDE)
        root = self.root_signature((((0, 1, 0), (1, 1, 0)),))
        shader = graphics.compile_shader(source)
        compute = graphics.ComputeDesc(root, c.addressof(shader), len(shader) - 1)
        program = self.create_object(11, graphics.PIPELINE, (PTR,), c.byref(compute))
        commands = self.commands
        method(commands, 25, None, PTR)(commands, program)
        method(commands, 33, None, PTR)(commands, root)
        method(commands, 32, None, U32, PTR)(commands, 1, (PTR * 1)(views))
        method(commands, 35, None, U32, graphics.ADDRESS)(
            commands, 0, method(views, 10, graphics.ADDRESS)(views))
        method(commands, 14, None, U32, U32, U32)(commands, *dispatch)
        self.transition(target, 8, 0x800)
        self.copy_texture(
            graphics.placed(readback, 0, width, rows, graphics.R32_UINT),
            graphics.subresource(target, 0),
        )
        self.submit(1)
        self.finish(1)
        data = self.read(readback, row_pitch * rows)
        return tuple(struct.unpack_from(f"<{width}I", data, y * row_pitch) for y in range(rows))

    def test_shader_reads_selected_mips_of_a_placed_volume(self):
        desc = texture.resource()
        desc.dimension, desc.width, desc.height, desc.array, desc.mips = 4, 32, 32, 32, 6
        desc.format = graphics.R8G8B8A8_UNORM
        base = self.tile_subresources(desc)
        first_mip, levels = 1, 3
        views = self.heap(2, True)
        destination = method(views, 9, graphics.ADDRESS)(views)
        view = c.create_string_buffer(struct.pack(
            "<10IQ", desc.format, 8, texture.DEFAULT_COMPONENT_MAPPING, 0,
            first_mip, levels, 0, 0, 0, 0, base))
        method(self.device, 70, None, PTR, PTR, graphics.ADDRESS)(
            self.device, c.byref(desc), view, destination)

        self.recorder()
        (actual,) = self.read_with_compute(views, VOLUME_MIP_SHADER, (levels, 1, 1), (levels, 1))
        expected = []
        for mip in range(first_mip, first_mip + levels):
            width, height, depth = desc.width >> mip, desc.height >> mip, desc.array >> mip
            expected.append((levels << 24) | (depth << 16) | (width << 8)
                            | layer_red(depth - 1, width - 1, height - 1, mip))
        self.assertEqual(actual, tuple(expected))

    def test_shader_reads_placed_volume_with_multiple_slices(self):
        self.check_volume(9, 7, 5)

    def test_single_voxel_retains_its_three_dimensional_view(self):
        self.check_volume(1, 1, 1)

    def check_volume(self, width, height, depth):
        memory.XMEM = self.modules[0]
        base = memory.reserve_graphics(1)
        frames = memory.physical_frames(1)
        self.addCleanup(memory.release_placeholder, base, 1)
        self.addCleanup(memory.release_frames, frames)
        self.addCleanup(memory.map_frames, base, 1)
        self.assertEqual(memory.map_frames(base, 1, frames), base)

        desc = texture.resource()
        desc.dimension, desc.width, desc.height, desc.array = 4, width, height, depth
        desc.format = graphics.R8G8B8A8_UNORM
        xg = c.WinDLL(str(graphics.DIRECTORY / "xg_xs.dll"))
        make = graphics.bind(xg, "XGCreateTextureComputer", HR, PTR, graphics.OUT)
        plan = PTR()
        self.assertEqual(make(c.byref(desc), c.byref(plan)), 0)
        self.addCleanup(method(plan, 1, U32), plan)
        layout = LayoutOut()
        self.assertEqual(method(plan, 2, HR, PTR)(plan, c.byref(layout)), 0)
        self.assertLessEqual(layout.size, memory.PAGE_BYTES)
        expected = tuple((x * 17 + y * 31 + z * 53 + 7) & 255
                         for z in range(depth) for y in range(height) for x in range(width))
        linear = c.create_string_buffer(bytes(channel for value in expected for channel in (value, 0, 0, 255)))
        tile = method(plan, 8, HR, PTR, U32, U32, PTR, U32, U32)
        self.assertEqual(tile(plan, base, 0, 0, linear, width * 4, width * height * 4), 0)

        device = self.device
        heap = self.heap(2, True)
        start = method(heap, 9, graphics.ADDRESS)(heap)
        srv = c.create_string_buffer(struct.pack(
            "<10IQ", desc.format, 8, texture.DEFAULT_COMPONENT_MAPPING, 0,
            0, 1, 0, 0xCDCDCDCD, 0, 0, base))
        method(device, 70, None, PTR, PTR, graphics.ADDRESS)(device, c.byref(desc), srv, start)
        target = self.texture(width, height * depth, 1, graphics.R32_UINT, 8, flags=4)
        readback = self.buffer(256 * height * depth, 3, 0x400)
        uav = (U32 * 10)(graphics.R32_UINT, graphics.TEXTURE2D_VIEW)
        method(device, 19, None, PTR, PTR, PTR, graphics.ADDRESS)(
            device, target, None, c.byref(uav), start + graphics.STRIDE)
        root = self.root_signature((((0, 1, 0), (1, 1, 0)),))
        shader = graphics.compile_shader(VOLUME_SHADER)
        compute = graphics.ComputeDesc(root, c.addressof(shader), len(shader) - 1)
        program = self.create_object(11, graphics.PIPELINE, (PTR,), c.byref(compute))
        self.recorder()
        commands = self.commands
        method(commands, 25, None, PTR)(commands, program)
        method(commands, 33, None, PTR)(commands, root)
        method(commands, 32, None, U32, PTR)(commands, 1, (PTR * 1)(heap))
        method(commands, 35, None, U32, graphics.ADDRESS)(commands, 0, method(heap, 10, graphics.ADDRESS)(heap))
        method(commands, 14, None, U32, U32, U32)(commands, width, height, depth)
        self.transition(target, 8, 0x800)
        self.copy_texture(
            graphics.placed(readback, 0, width, height * depth, graphics.R32_UINT),
            graphics.subresource(target, 0),
        )
        self.submit(1)
        self.finish(1)
        data = self.read(readback, 256 * height * depth)
        actual = tuple(value for row in range(height * depth)
                       for value in struct.unpack_from(f"<{width}I", data, row * 256))
        self.assertEqual(actual, expected)

    def test_shader_reads_current_mapping_through_a_copied_view(self):
        memory.XMEM = self.modules[0]
        base = memory.reserve_graphics(1)
        frames = memory.physical_frames(2)
        address = base + texture.BLOCK_BYTES
        self.addCleanup(memory.release_placeholder, base, 1)
        self.addCleanup(memory.release_frames, frames)
        self.addCleanup(memory.map_frames, base, 1)

        def map_frame(index):
            page = (memory.SIZE_T * 1)(frames[index])
            self.assertEqual(memory.map_frames(base, 1, page), base)

        map_frame(0)
        c.memmove(address, texture.tiled(0), texture.TILED_BYTES)
        device = self.device
        staging = self.heap(1, False)
        views = self.heap(2, True)
        staging_start = method(staging, 9, graphics.ADDRESS)(staging)
        views_start = method(views, 9, graphics.ADDRESS)(views)
        views_gpu = method(views, 10, graphics.ADDRESS)(views)
        create = method(device, 70, None, PTR, PTR, graphics.ADDRESS)
        desc = texture.resource()
        srv = c.create_string_buffer(texture.view(address))
        create(device, c.byref(desc), srv, staging_start)
        invalid = c.create_string_buffer(texture.view(address + 1))
        self.assert_diagnostic(create, device, c.byref(desc), invalid, staging_start)
        method(device, 24, None, U32, graphics.ADDRESS, graphics.ADDRESS, U32)(
            device, 1, views_start, staging_start, 0)
        self.drop(staging)

        target = self.texture(texture.WIDTH, texture.HEIGHT, 1, graphics.R32_UINT, 8, flags=4)
        readback = self.buffer(texture.TILED_BYTES * 4, 3, 0x400)
        uav = (U32 * 10)(graphics.R32_UINT, graphics.TEXTURE2D_VIEW)
        method(device, 19, None, PTR, PTR, PTR, graphics.ADDRESS)(
            device, target, None, c.byref(uav), views_start + graphics.STRIDE)
        root = self.root_signature((((0, 1, 0), (1, 1, 0)),))
        shader = graphics.compile_shader(SHADER)
        compute = graphics.ComputeDesc(root, c.addressof(shader), len(shader) - 1)
        program = self.create_object(11, graphics.PIPELINE, (PTR,), c.byref(compute))
        self.recorder()
        commands = self.commands
        method(commands, 25, None, PTR)(commands, program)
        method(commands, 33, None, PTR)(commands, root)
        method(commands, 32, None, U32, PTR)(commands, 1, (PTR * 1)(views))
        method(commands, 35, None, U32, graphics.ADDRESS)(commands, 0, views_gpu)
        method(commands, 14, None, U32, U32, U32)(commands, texture.WIDTH // 8, texture.HEIGHT // 8, 1)
        self.transition(target, 8, 0x800)
        self.copy_texture(
            graphics.placed(readback, 0, texture.WIDTH, texture.HEIGHT, graphics.R32_UINT),
            graphics.subresource(target, 0),
        )
        self.transition(target, 0x800, 8)

        def compare(generation):
            data = self.read(readback, texture.TILED_BYTES * 4)
            rows = bytes(value for value, in struct.iter_unpack("<I", data))
            self.assertEqual(texture.mismatches(rows, generation)[:8], [])

        self.submit(1)
        self.finish(1)
        compare(0)

        execute = method(self.queue, 10, None, U32, PTR)
        lists = (PTR * 1)(commands)
        self.assertEqual(memory.map_frames(base, 1), base)
        self.assert_diagnostic(execute, self.queue, 1, lists)
        map_frame(1)
        c.memmove(address, texture.tiled(1), texture.TILED_BYTES)
        execute(self.queue, 1, lists)
        self.assertEqual(method(self.queue, 16, HR, PTR, U64)(self.queue, self.fence, 2), 0)
        self.finish(2)
        compare(1)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description="Sample a placed texture with the guest device.")
    parser.add_argument("directory", type=Path)
    graphics.DIRECTORY = parser.parse_args().directory.resolve(strict=True)
    suite = unittest.TestSuite(PlacedTextureCheck(case) for case in (
        "test_addressed_resource_samples_each_mip_after_page_replacement",
        "test_placed_srv_samples_each_mip_after_page_replacement",
        "test_placed_srv_samples_selected_mips",
        "test_shader_reads_current_mapping_through_a_copied_view",
        "test_shader_reads_placed_volume_with_multiple_slices",
        "test_shader_reads_selected_mips_of_a_placed_volume",
        "test_single_voxel_retains_its_three_dimensional_view",
        "test_shader_samples_a_single_texel_on_each_cube_face",
        "test_shader_samples_every_texel_on_each_cube_face",
        "test_shader_samples_two_full_cubes_from_an_array",
        "test_shader_samples_cubes_after_the_first_six_guest_faces",
        "test_shader_reads_a_six_layer_placed_array",
        "test_shader_reads_the_selected_layers_of_a_larger_placed_array",
        "test_a_single_selected_layer_remains_an_array_view",
        "test_shader_reads_selected_layers_and_mips_of_a_placed_array",
        "test_shader_reads_linear_placed_srgb_texture_1d",
    ))
    raise SystemExit(0 if unittest.TextTestRunner(verbosity=2).run(suite).wasSuccessful() else 1)
