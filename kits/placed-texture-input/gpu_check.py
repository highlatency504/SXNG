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


class PlacedTextureCheck(graphics.DescriptorCompute):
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
        "test_shader_reads_current_mapping_through_a_copied_view",
        "test_shader_reads_placed_volume_with_multiple_slices",
        "test_single_voxel_retains_its_three_dimensional_view",
    ))
    raise SystemExit(0 if unittest.TextTestRunner(verbosity=2).run(suite).wasSuccessful() else 1)
