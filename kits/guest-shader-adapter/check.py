import argparse
import ctypes as c
from pathlib import Path
import struct
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "compat-abi"))
import check_views as views

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "first-frame"))
from check import HEIGHT, WIDTH, Viewport, triangle_description
from check_abi import HR, INVALID_ARGUMENT, OUT, PTR, U32, U64, RootDesc, VersionedRoot, bind, blob_bytes
from check_device import guid, method


FIXTURES = None
R32_FLOAT = 41
DATA = (0x11111111, 0x22222222, 0x33333333, 0x44444444)


class RootParameter(c.Structure):
    _fields_ = [("type", U32), ("payload", U64 * 2), ("visibility", U32)]


class NativeShaderAdapter(views.DescriptorCompute):
    def root(self, *, graphics=False, flags=0, sampled=False):
        if sampled:
            ranges = views.DescriptorRange(0, 1, 0, 0, 0xFFFFFFFF)
            first = RootParameter(0, (U64 * 2)(1, c.addressof(ranges)), 0)
        else:
            first = RootParameter(1, (U64 * 2)(0, 4 if graphics else 2), 0)
        output = RootParameter(4, (U64 * 2)(1, 0), 0)
        entries = [first] if graphics else [first, output]
        parameters = (RootParameter * len(entries))(*entries)
        self.assertEqual(c.sizeof(RootParameter), 32)
        request = VersionedRoot(1, RootDesc(len(parameters), c.addressof(parameters), 0, None, flags))
        serialize = bind(self.modules[1], "D3D12SerializeVersionedRootSignature", HR, PTR, OUT, OUT)
        blob, errors = PTR(), PTR()
        status = serialize(c.byref(request), c.byref(blob), c.byref(errors))
        details = blob_bytes(errors).decode(errors="replace") if errors.value else ""
        self.assertEqual(status, 0, details)
        data = blob_bytes(blob)
        return self.create_object(16, views.ROOT_SIGNATURE, (U32, c.c_char_p, views.ADDRESS), 0, data, len(data))

    def make_program(self, root, code):
        shader = c.create_string_buffer(code)
        request = views.ComputeDesc(root, c.addressof(shader), len(code))
        return self.create_object(11, views.PIPELINE, (PTR,), c.byref(request))

    def test_native_dispatch_retains_constants_root_buffer_and_program(self):
        self.check_dispatch(self.root())

    def test_native_dispatch_with_direct_heap_flags_uses_its_translated_interface(self):
        self.check_dispatch(self.root(flags=0xC00))

    def check_dispatch(self, root):
        self.recorder()
        fence = 1
        for width in (32, 64):
            for name in ("constants", "program-data"):
                with self.subTest(wave=width, shader=name):
                    if fence > 1:
                        self.restart()
                    code = (FIXTURES / f"{name}-{width}.dxbc").read_bytes()
                    program = self.make_program(root, code)
                    size = 8 * 4 * c.sizeof(U32)
                    output = self.buffer(size, 1, 0, flags=4)
                    output_addr = method(output, 11, U64)(output)
                    readback = self.buffer(size, 3, 0x400)
                    method(self.commands, 25, None, PTR)(self.commands, program)
                    method(self.commands, 33, None, PTR)(self.commands, root)
                    words = (U32 * 2)(0x10203040, 0xDEADBEEF)
                    method(self.commands, 39, None, U32, U32, PTR, U32)(
                        self.commands, 0, len(words), words, 0,
                    )
                    method(self.commands, 37, None, U32, U32, U32)(self.commands, 0, 0x77, 1)
                    method(self.commands, 45, None, U32, U64)(self.commands, 1, output_addr)
                    self.transition(output, 0, 8)
                    method(self.commands, 14, None, U32, U32, U32)(self.commands, 1, 1, 1)
                    self.transition(output, 8, 0x800)
                    self.copy_buffer(readback, output, size)
                    self.drop(program)
                    self.drop(output)
                    self.submit(fence)
                    self.finish(fence)
                    expected = (0x10203040, 0x77) * 2 if name == "constants" else DATA
                    self.assertEqual(struct.unpack("<32I", self.read(readback, size)), expected * 8)
                    fence += 1

    def test_packed_static_samplers_filter_and_address_texture(self):
        root = self.root(sampled=True)
        program = self.make_program(root, (FIXTURES / "static-samplers.dxbc").read_bytes())
        upload = self.buffer(512, 2, 0xAC3)
        source = self.texture(2, 2, 1, R32_FLOAT, 0x400)
        row = struct.pack("<2f", 0.0, 1.0)
        self.write_upload(upload, 0, row + bytes(256 - len(row)) + row)
        heap = self.heap(1, True)
        start = method(heap, 10, views.ADDRESS)(heap)
        srv = (U32 * 10)(R32_FLOAT, views.TEXTURE2D_VIEW, views.DEFAULT_COMPONENT_MAPPING, 0, 0, 1)
        method(self.device, 18, None, PTR, PTR, views.ADDRESS)(self.device, source, c.byref(srv), start)

        size = 3 * c.sizeof(U32)
        output = self.buffer(size, 1, 0, flags=4)
        output_addr = method(output, 11, U64)(output)
        readback = self.buffer(size, 3, 0x400)
        self.recorder()
        commands = self.commands
        self.copy_texture(views.subresource(source, 0), views.placed(upload, 0, 2, 2, R32_FLOAT))
        self.transition(source, 0x400, 0x40)
        self.transition(output, 0, 8)
        method(commands, 25, None, PTR)(commands, program)
        method(commands, 32, None, U32, PTR)(commands, 1, (PTR * 1)(heap))
        method(commands, 33, None, PTR)(commands, root)
        method(commands, 35, None, U32, views.ADDRESS)(commands, 0, start)
        method(commands, 45, None, U32, U64)(commands, 1, output_addr)
        method(commands, 14, None, U32, U32, U32)(commands, 1, 1, 1)
        self.transition(output, 8, 0x800)
        self.copy_buffer(readback, output, size)
        self.submit(1)
        self.finish(1)
        self.assertEqual(struct.unpack("<3f", self.read(readback, size)), (1.0, 0.75, 1.0))

    def test_native_vertex_and_pixel_render_exact_colors(self):
        root = self.root(graphics=True)
        vertex, pixel = (c.create_string_buffer((FIXTURES / f"{name}.dxbc").read_bytes())
                         for name in ("vertex", "pixel"))
        desc = triangle_description(root, vertex, pixel)
        program = self.create_object(10, views.PIPELINE, (PTR,), c.byref(desc))
        self.recorder()
        commands = self.commands
        target = self.texture(WIDTH, HEIGHT, 1, 28, 4, flags=1)
        heap = self.heap(1, False, 2)
        handle = views.ADDRESS(method(heap, 9, views.ADDRESS)(heap))
        method(self.device, 20, None, PTR, PTR, views.ADDRESS)(self.device, target, None, handle)
        method(commands, 52, None, views.ADDRESS, PTR, U32, PTR)(
            commands, handle, (c.c_float * 4)(0, 0, 1, 1), 0, None,
        )
        method(commands, 50, None, U32, PTR, c.c_int32, PTR)(commands, 1, c.byref(handle), 0, None)
        method(commands, 25, None, PTR)(commands, program)
        method(commands, 34, None, PTR)(commands, root)
        color = (U32 * 4)(0x3F800000, 0, 0, 0)
        method(commands, 40, None, U32, U32, PTR, U32)(commands, 0, len(color), color, 0)
        method(commands, 38, None, U32, U32, U32)(commands, 0, 0x3F800000, 3)
        method(commands, 20, None, U32)(commands, 4)
        method(commands, 21, None, U32, PTR)(
            commands, 1, c.byref(Viewport(0, 0, WIDTH, HEIGHT, 0, 1)),
        )
        method(commands, 22, None, U32, PTR)(commands, 1, c.byref(views.Rect(0, 0, WIDTH, HEIGHT)))
        method(commands, 12, None, U32, U32, U32, U32)(commands, 3, 1, 0, 0)
        readback = self.buffer(256 * HEIGHT, 3, 0x400)
        self.transition(target, 4, 0x800)
        self.copy_texture(views.placed(readback, 0, WIDTH, HEIGHT), views.subresource(target, 0))
        self.submit(1)
        self.finish(1)
        red, blue = bytes((255, 0, 0, 255)), bytes((0, 0, 255, 255))
        expected = b"".join(
            red if x >= 16 and y >= 10 and 20 * (x + .5 - 16) + 32 * (y + .5 - 10) < 640 else blue
            for y in range(HEIGHT) for x in range(WIDTH)
        )
        self.assertEqual(self.read(readback, 256 * HEIGHT), expected)

    def test_rejects_malformed_guest_metadata(self):
        root = self.root()
        code = bytearray((FIXTURES / "constants-32.dxbc").read_bytes())
        at = code.index(b"XDAT")
        code[at + 4:at + 8] = (2**32 - 1).to_bytes(4, "little")
        shader = c.create_string_buffer(bytes(code))
        request = views.ComputeDesc(root, c.addressof(shader), len(code))
        pipeline = method(self.device, 11, HR, PTR, PTR, OUT)
        result = PTR(1)
        self.assertEqual(pipeline(self.device, c.byref(request), guid(views.PIPELINE), c.byref(result)),
                         INVALID_ARGUMENT)
        self.assertIsNone(result.value)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("dlls", type=Path)
    parser.add_argument("fixtures", type=Path)
    args = parser.parse_args()
    views.DIRECTORY = args.dlls.resolve(strict=True)
    FIXTURES = args.fixtures.resolve(strict=True)
    suite = unittest.TestSuite(NativeShaderAdapter(name) for name in (
        "test_native_dispatch_retains_constants_root_buffer_and_program",
        "test_native_dispatch_with_direct_heap_flags_uses_its_translated_interface",
        "test_packed_static_samplers_filter_and_address_texture",
        "test_native_vertex_and_pixel_render_exact_colors",
        "test_rejects_malformed_guest_metadata",
    ))
    sys.exit(0 if unittest.TextTestRunner(verbosity=2).run(suite).wasSuccessful() else 1)
