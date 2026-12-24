import argparse
import ctypes as c
from dataclasses import dataclass
from pathlib import Path
import unittest

from check_abi import HR, INVALID_ARGUMENT, NOT_IMPLEMENTED, OUT, PTR, TextureDesc, U32, U64, bind


DIRECTORY = None
E_POINTER = -2147467261
TEXTURE_1D = 2
TEXTURE_2D = 3
TEXTURE_3D = 4
ROW_MAJOR = 1
XBOX_LINEAR = 0x100
XBOX_4KB_S = 0x105
XBOX_64KB_S = 0x109
XBOX_4KB_S_X = 0x115
E_FAIL = -2147467259
R8_UNORM = 61
RGBA8_UNORM = 28
BC1_UNORM = 71
BC3_UNORM = 77
FORMATS = {
    R8_UNORM: (1, 1),
    RGBA8_UNORM: (4, 1),
    BC1_UNORM: (8, 4),
    BC3_UNORM: (16, 4),
}
GUARD = 32
IMAGE_SENTINEL = 0xD1
INPUT_SENTINEL = 0xA7
OUTPUT_SENTINEL = 0xB9


class MipOut(c.Structure):
    _fields_ = [
        ("size", U64),
        ("offset", U64),
        ("slice_size", U64),
        ("pitch_texels", U32),
        ("pitch_bytes", U32),
        ("alignment", U32),
        ("padded", U32 * 3),
        ("elements", U32 * 2),
        ("texels", U32 * 2),
        ("depth_or_array", U32),
        ("samples", U32),
        ("swizzle", U32),
        ("bank_rotation", U64 * 2),
        ("slice_depth", U32),
        ("in_tail", U32),
        ("tail_position", U32),
    ]


class PlaneOut(c.Structure):
    _fields_ = [
        ("usage", U32),
        ("size", U64),
        ("slice_size", U64),
        ("offset", U64),
        ("alignment", U64),
        ("element_bytes", U32),
        ("standard_mips", U32),
        ("tail_mips", U32),
        ("mips", MipOut * 15),
    ]


class LayoutOut(c.Structure):
    _fields_ = [
        ("size", U64),
        ("alignment", U64),
        ("mips", U32),
        ("planes", U32),
        ("plane", PlaneOut * 4),
        ("dimension", U32),
    ]


class PackedMips(c.Structure):
    _fields_ = [
        ("standard", c.c_uint8),
        ("packed", c.c_uint8),
        ("reserved", c.c_uint16),
        ("tiles", U32),
        ("start", U32),
    ]


class SubresourceTiling(c.Structure):
    _fields_ = [
        ("width", U32),
        ("height", c.c_uint16),
        ("depth", c.c_uint16),
        ("start", U32),
    ]

@dataclass(frozen=True)
class Mip:
    width: int
    height: int
    depth: int
    element_width: int
    element_height: int
    padded_height: int
    pitch_elements: int
    pitch_bytes: int
    slice_bytes: int


def divide_up(value, divisor):
    return (value + divisor - 1) // divisor


def descriptor(dimension=TEXTURE_2D, width=7, height=5, layers=2,
               mips=3, fmt=RGBA8_UNORM, layout=ROW_MAJOR):
    return TextureDesc(dimension, 0, width, height, layers, mips, fmt, 1, 0, layout, 0)


class ExpectedLayout:
    def __init__(self, desc):
        self.layers = desc.array
        self.volume = desc.dimension == TEXTURE_3D
        self.element_bytes, self.block = FORMATS[desc.format]
        depth_extent = self.layers if self.volume else 1
        self.mip_count = desc.mips or max(desc.width, desc.height, depth_extent).bit_length()
        base_elements_x = divide_up(desc.width, self.block)
        base_elements_y = divide_up(desc.height, self.block)
        self.mips = []

        for level in range(self.mip_count):
            width = max(desc.width >> level, 1)
            height = max(desc.height >> level, 1)
            depth = max(self.layers >> level, 1) if self.volume else self.layers
            element_width = divide_up(width, self.block)
            element_height = divide_up(height, self.block)
            divisor = 1 << level
            padded_x = divide_up(base_elements_x, divisor)
            padded_y = divide_up(base_elements_y, divisor)
            pitch_bytes = divide_up(padded_x * self.element_bytes, 256) * 256
            self.mips.append(Mip(width, height, depth, element_width, element_height,
                                 padded_y, pitch_bytes // self.element_bytes, pitch_bytes,
                                 pitch_bytes * padded_y))

        self.offsets = [sum(mip.slice_bytes for mip in self.mips[level + 1:])
                        for level in range(self.mip_count)]
        self.slice_bytes = sum(mip.slice_bytes for mip in self.mips)
        self.size = self.slice_bytes * self.layers

    @property
    def subresource_count(self):
        return self.mip_count if self.volume else self.mip_count * self.layers

    def element_offset(self, level, x, y, z):
        return (z * self.slice_bytes + self.offsets[level]
                + y * self.mips[level].pitch_bytes + x * self.element_bytes)

    def decode_subresource(self, subresource):
        level = subresource % self.mip_count
        first_layer = 0 if self.volume else subresource // self.mip_count
        copy_depth = self.mips[level].depth if self.volume else 1
        return level, first_layer, copy_depth


class GuardedBuffer:
    def __init__(self, size, sentinel):
        self.expected = bytearray([sentinel]) * (size + GUARD * 2)
        self.storage = c.create_string_buffer(bytes(self.expected), len(self.expected))
        self.pointer = c.addressof(self.storage) + GUARD

    def write(self, offset, data):
        self.expect(offset, data)
        c.memmove(self.pointer + offset, data, len(data))

    def expect(self, offset, data):
        start = GUARD + offset
        self.expected[start:start + len(data)] = data

    def verify(self, case):
        case.assertEqual(self.storage.raw, bytes(self.expected))


def method(obj, slot, result, *arguments):
    table = c.cast(obj, c.POINTER(c.POINTER(PTR))).contents
    return c.WINFUNCTYPE(result, PTR, *arguments)(table[slot])


class XgTextureCheck(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.dll = c.WinDLL(str(DIRECTORY / "xg_xs.dll"), use_last_error=True)
        cls.create = bind(cls.dll, "XGCreateTextureComputer", HR, c.POINTER(TextureDesc), OUT)
        cls.suggest = bind(cls.dll, "XGSuggestSwizzleMode", HR, c.POINTER(TextureDesc), U32, c.POINTER(U32))

    def create_object(self, desc):
        obj = PTR()
        self.assertEqual(self.create(c.byref(desc), c.byref(obj)), 0)
        self.assertTrue(obj.value)
        self.addCleanup(self.release_object, obj)
        return obj

    def release_object(self, obj):
        if obj.value:
            method(obj, 1, U32)(obj)
            obj.value = None

    def get_layout(self, obj):
        storage = GuardedBuffer(c.sizeof(LayoutOut), 0x92)
        output = c.cast(storage.pointer, c.POINTER(LayoutOut))
        self.assertEqual(method(obj, 2, HR, c.POINTER(LayoutOut))(obj, output), 0)
        self.assertEqual(storage.storage.raw[:GUARD], bytes([0x92]) * GUARD)
        self.assertEqual(storage.storage.raw[-GUARD:], bytes([0x92]) * GUARD)
        raw = bytes(output.contents)
        self.assertEqual(raw[6972:6976], bytes(4))
        for plane in range(4):
            base = 24 + plane * 1736
            self.assertEqual(raw[base + 4:base + 8], bytes(4))
            self.assertEqual(raw[base + 52:base + 56], bytes(4))
            for mip in range(15):
                start = base + 56 + mip * 112
                self.assertEqual(raw[start + 76:start + 80], bytes(4))
                self.assertEqual(raw[start + 108:start + 112], bytes(4))
        return LayoutOut.from_buffer_copy(output.contents)

    def check_layout(self, desc, obj):
        expected = ExpectedLayout(desc)
        layout = self.get_layout(obj)
        self.assertEqual((layout.size, layout.alignment, layout.mips, layout.planes, layout.dimension),
                         (expected.size, 256, expected.mip_count, 1, desc.dimension))

        plane = layout.plane[0]
        self.assertEqual((plane.usage, plane.size, plane.slice_size, plane.offset, plane.alignment),
                         (1, expected.size, expected.slice_bytes, 0, 256))
        self.assertEqual((plane.element_bytes, plane.standard_mips, plane.tail_mips),
                         (expected.element_bytes, expected.mip_count, 0))

        for level, mip in enumerate(expected.mips):
            observed = plane.mips[level]
            expected_size = mip.slice_bytes * (expected.layers if expected.volume else 1)
            with self.subTest(level=level):
                self.assertEqual((observed.size, observed.offset, observed.slice_size),
                                 (expected_size, expected.offsets[level], mip.slice_bytes))
                self.assertEqual((observed.pitch_texels, observed.pitch_bytes, observed.alignment),
                                 (mip.pitch_elements * expected.block, mip.pitch_bytes, 256))
                self.assertEqual(tuple(observed.padded),
                                 (mip.pitch_elements, mip.padded_height, expected.layers))
                self.assertEqual(tuple(observed.elements), (mip.element_width, mip.element_height))
                self.assertEqual(tuple(observed.texels), (mip.width, mip.height))
                self.assertEqual((observed.depth_or_array, observed.samples, observed.in_tail),
                                 (mip.depth, 1, 0))

        offset = method(obj, 6, U64, U32, U32, U64, U32, U32, U32, c.POINTER(U32))
        for level, mip in enumerate(expected.mips):
            for x, y, z in ((0, 0, 0), (mip.element_width - 1, mip.element_height - 1, mip.depth - 1)):
                bit = U32(0xFFFFFFFF)
                self.assertEqual(offset(obj, 0, level, x, y, z, 0, c.byref(bit)),
                                 expected.element_offset(level, x, y, z))
                self.assertEqual(bit.value, 0)

        return expected

    def check_roundtrip(self, desc):
        obj = self.create_object(desc)
        expected = self.check_layout(desc, obj)
        image = GuardedBuffer(expected.size, IMAGE_SENTINEL)
        copy_into = method(obj, 8, HR, PTR, U32, U32, PTR, U32, U32)
        copy_from = method(obj, 9, HR, PTR, U32, U32, U32, PTR, U32, U32)

        for subresource in range(expected.subresource_count):
            level, first_layer, copy_depth = expected.decode_subresource(subresource)
            mip = expected.mips[level]
            active_row = mip.element_width * expected.element_bytes
            input_row = active_row + 13
            input_depth = input_row * mip.element_height + 17
            output_row = active_row + 31
            output_depth = output_row * mip.element_height + 23
            source = GuardedBuffer(input_depth * copy_depth, INPUT_SENTINEL)
            restored = GuardedBuffer(output_depth * copy_depth, OUTPUT_SENTINEL)

            for layer in range(copy_depth):
                for row in range(mip.element_height):
                    payload = bytes((subresource * 19 + layer * 23 + row * 29 + index * 31) % 127
                                    for index in range(active_row))
                    source.write(layer * input_depth + row * input_row, payload)
                    image.expect(expected.element_offset(level, 0, row, first_layer + layer), payload)
                    restored.expect(layer * output_depth + row * output_row, payload)

            with self.subTest(subresource=subresource):
                self.assertEqual(copy_into(obj, image.pointer, 0, subresource, source.pointer,
                                           input_row, input_depth), 0)
                source.verify(self)
                image.verify(self)
                self.assertEqual(copy_from(obj, restored.pointer, 0, subresource, 0, image.pointer,
                                           output_row, output_depth), 0)
                restored.verify(self)
                image.verify(self)

    def check_tiled(self, desc, size, slab, alignment, first_tail, anchors):
        obj = self.create_object(desc)
        layout = self.get_layout(obj)
        geometry = ExpectedLayout(desc)
        self.assertEqual((layout.size, layout.alignment, layout.mips, layout.planes, layout.dimension),
                         (size, alignment, geometry.mip_count, 1, desc.dimension))
        plane = layout.plane[0]
        self.assertEqual((plane.size, plane.slice_size, plane.alignment, plane.element_bytes),
                         (size, slab, alignment, geometry.element_bytes))
        self.assertEqual((plane.standard_mips, plane.tail_mips),
                         (first_tail, geometry.mip_count - first_tail))

        for level, mip in enumerate(geometry.mips):
            observed = plane.mips[level]
            self.assertEqual(tuple(observed.elements), (mip.element_width, mip.element_height))
            self.assertEqual(tuple(observed.texels), (mip.width, mip.height))
            self.assertEqual((observed.depth_or_array, observed.samples), (mip.depth, 1))
            self.assertEqual(observed.in_tail, int(level >= first_tail))

        offset = method(obj, 6, U64, U32, U32, U64, U32, U32, U32, c.POINTER(U32))
        copy_into = method(obj, 8, HR, PTR, U32, U32, PTR, U32, U32)
        copy_from = method(obj, 9, HR, PTR, U32, U32, U32, PTR, U32, U32)
        bytes_per_element = geometry.element_bytes
        image = GuardedBuffer(size, IMAGE_SENTINEL)
        markers_by_subresource = {}
        for index, (level, x, y, z, native_offset) in enumerate(anchors):
            bit = U32(91)
            self.assertEqual(offset(obj, 0, level, x, y, z, 0, c.byref(bit)), native_offset)
            self.assertEqual(bit.value, 0)
            marker = bytes((index * 19 + i * 31) % 127 for i in range(bytes_per_element))
            image.write(native_offset, marker)
            subresource = level if geometry.volume else level + z * geometry.mip_count
            depth_index = z if geometry.volume else 0
            markers_by_subresource.setdefault(subresource, []).append((x, y, depth_index, marker))

        for subresource, markers in markers_by_subresource.items():
            level, _, depths = geometry.decode_subresource(subresource)
            mip = geometry.mips[level]
            active_row = mip.element_width * bytes_per_element
            row_pitch = active_row + 3 * bytes_per_element
            depth_pitch = row_pitch * mip.element_height + 5 * bytes_per_element
            restored = GuardedBuffer(depth_pitch * depths, OUTPUT_SENTINEL)
            for layer in range(depths):
                for row in range(mip.element_height):
                    restored.expect(layer * depth_pitch + row * row_pitch, bytes([IMAGE_SENTINEL]) * active_row)

            for x, y, layer, marker in markers:
                restored.expect(layer * depth_pitch + y * row_pitch + x * bytes_per_element, marker)
            self.assertEqual(copy_from(obj, restored.pointer, 0, subresource, 0, image.pointer,
                                       row_pitch, depth_pitch), 0)
            restored.verify(self)
            image.verify(self)

        image = GuardedBuffer(size, IMAGE_SENTINEL)
        occupied = set()
        for subresource in range(geometry.subresource_count):
            level, first_layer, depths = geometry.decode_subresource(subresource)
            mip = geometry.mips[level]
            active_row = mip.element_width * bytes_per_element
            input_row = active_row + 3 * bytes_per_element
            input_depth = input_row * mip.element_height + 5 * bytes_per_element
            output_row = active_row + 7 * bytes_per_element
            output_depth = output_row * mip.element_height + 9 * bytes_per_element
            source = GuardedBuffer(input_depth * depths, INPUT_SENTINEL)
            restored = GuardedBuffer(output_depth * depths, OUTPUT_SENTINEL)
            for layer in range(depths):
                for row in range(mip.element_height):
                    payload = bytes((subresource * 19 + layer * 23 + row * 29 + index * 31) % 127
                                    for index in range(active_row))
                    source.write(layer * input_depth + row * input_row, payload)
                    restored.expect(layer * output_depth + row * output_row, payload)
                    for x in range(mip.element_width):
                        address = offset(obj, 0, level, x, row, first_layer + layer, 0, None)
                        self.assertTrue(address % bytes_per_element == 0 and address + bytes_per_element <= size)
                        self.assertNotIn(address, occupied, (subresource, x, row, layer))
                        occupied.add(address)
                        pixel = x * bytes_per_element
                        image.expect(address, payload[pixel:pixel + bytes_per_element])

            with self.subTest(subresource=subresource):
                self.assertEqual(copy_into(obj, image.pointer, 0, subresource, source.pointer,
                                           input_row, input_depth), 0)
                source.verify(self)
                image.verify(self)
                self.assertEqual(copy_from(obj, restored.pointer, 0, subresource, 0, image.pointer,
                                           output_row, output_depth), 0)
                restored.verify(self)
                image.verify(self)

        return obj, layout

    def test_tiled_4kb_default_and_explicit(self):
        anchors = (
            (0, 0, 0, 0, 0x0000), (0, 1, 0, 0, 0x0004),
            (0, 7, 0, 0, 0x008C), (0, 8, 0, 0, 0x0200),
            (0, 31, 0, 0, 0x0A8C), (0, 32, 0, 0, 0x1000),
            (0, 33, 0, 0, 0x1004), (0, 0, 1, 0, 0x0010),
            (0, 0, 3, 0, 0x0030), (0, 127, 3, 0, 0x3ABC),
        )
        for layout_mode in (0, XBOX_4KB_S):
            with self.subTest(layout=layout_mode):
                desc = descriptor(TEXTURE_2D, 128, 4, 1, 1, RGBA8_UNORM, layout_mode)
                _, layout = self.check_tiled(desc, 0x4000, 0x4000, 0x1000, 1, anchors)
                self.assertEqual(layout.plane[0].mips[0].pitch_bytes, 512)
                self.assertEqual(tuple(layout.plane[0].mips[0].padded)[:2], (128, 32))

    def test_tiled_64kb_3d_thick_mips_and_tail(self):
        anchors = (
            (0, 0, 0, 0, 0x20000), (0, 1, 0, 0, 0x20004),
            (0, 0, 1, 0, 0x20008), (0, 0, 0, 1, 0x20010),
            (0, 32, 0, 0, 0x30000), (0, 0, 32, 0, 0x40000),
            (0, 0, 0, 15, 0x22490), (0, 0, 0, 16, 0x80000),
            (0, 63, 63, 31, 0xBFFFC), (1, 0, 0, 0, 0x10000),
            (1, 0, 0, 15, 0x12490), (2, 0, 0, 0, 0x08000),
            (2, 1, 1, 1, 0x0801C), (3, 0, 0, 0, 0x04000),
            (4, 0, 0, 0, 0x01000), (5, 0, 0, 0, 0x00A00),
            (6, 0, 0, 0, 0x00900),
        )
        desc = descriptor(TEXTURE_3D, 64, 64, 32, 0, RGBA8_UNORM, XBOX_64KB_S)
        _, layout = self.check_tiled(desc, 0xC0000, 0x60000, 0x10000, 2, anchors)
        self.assertEqual((layout.plane[0].mips[0].offset, layout.plane[0].mips[1].offset),
                         (0x20000, 0x10000))
        self.assertEqual(layout.plane[0].mips[2].offset, 0)

    def test_tiled_64kb_array_layers_and_mips(self):
        anchors = (
            (0, 0, 0, 0, 0x10000), (0, 0, 0, 1, 0x30000),
            (0, 0, 0, 2, 0x50000), (0, 196, 130, 2, 0x5E024),
            (1, 0, 0, 2, 0x48000), (3, 23, 15, 2, 0x422F7),
        )
        desc = descriptor(TEXTURE_2D, 197, 131, 3, 4, R8_UNORM, XBOX_64KB_S)
        self.check_tiled(desc, 0x60000, 0x20000, 0x10000, 1, anchors)

    def test_tiled_compressed_odd_extents_and_mip_tail(self):
        anchors = (
            (0, 0, 0, 0, 0x0F000), (0, 0, 0, 1, 0x37000),
            (0, 129, 67, 1, 0x4F038), (2, 32, 16, 1, 0x2D000),
            (4, 7, 3, 1, 0x288F8), (7, 0, 0, 1, 0x28400),
        )
        desc = descriptor(TEXTURE_2D, 517, 269, 2, 8, BC1_UNORM, XBOX_4KB_S)
        self.check_tiled(desc, 0x50000, 0x28000, 0x1000, 4, anchors)
    def get_tiling(self, obj, count):
        total = U32()
        packed = PackedMips()
        shape = (U32 * 3)()
        requested = U32(count)
        tilings = (SubresourceTiling * count)()
        query = method(obj, 10, HR, c.POINTER(U32), c.POINTER(PackedMips),
                       c.POINTER(U32 * 3), c.POINTER(U32), U32, c.POINTER(SubresourceTiling))
        status = query(obj, c.byref(total), c.byref(packed), c.byref(shape),
                       c.byref(requested), 0, tilings)
        return status, total.value, packed, tuple(shape), requested.value, tilings

    def test_tiling_64kb_thin_native_shape(self):
        self.assertEqual((c.sizeof(PackedMips), c.sizeof(SubresourceTiling)), (12, 12))
        desc = descriptor(TEXTURE_2D, 256, 128, 1, 1, RGBA8_UNORM, XBOX_64KB_S)
        obj = self.create_object(desc)
        self.assertEqual(self.get_layout(obj).size, 0x20000)
        status, total, packed, shape, count, tilings = self.get_tiling(obj, 1)
        self.assertEqual((status, total, shape, count), (0, 2, (128, 128, 1), 1))
        self.assertEqual((packed.standard, packed.packed, packed.tiles, packed.start), (1, 0, 0, 0))
        self.assertEqual((tilings[0].width, tilings[0].height, tilings[0].depth, tilings[0].start),
                         (2, 1, 1, 0))

        for rejected, error in (
            (descriptor(TEXTURE_2D, 128, 4, 1, 1, RGBA8_UNORM, XBOX_4KB_S), E_FAIL),
            (descriptor(TEXTURE_3D, 64, 64, 32, 0, RGBA8_UNORM, XBOX_64KB_S), NOT_IMPLEMENTED),
            (descriptor(TEXTURE_2D, 256, 128, 3, 3, RGBA8_UNORM, XBOX_64KB_S), NOT_IMPLEMENTED),
        ):
            self.assertEqual(self.get_tiling(self.create_object(rejected), 1)[0], error)

    def test_xor_modes_expose_layout_without_byte_translation(self):
        for layout_mode in (0x118, 0x11B):
            with self.subTest(layout=layout_mode):
                desc = descriptor(TEXTURE_2D, 128, 128, 1, 1, RGBA8_UNORM, layout_mode)
                obj = self.create_object(desc)
                layout = self.get_layout(obj)
                self.assertEqual((layout.size, layout.alignment), (0x10000, 0x10000))
                image = GuardedBuffer(layout.size, IMAGE_SENTINEL)
                source = GuardedBuffer(layout.size, INPUT_SENTINEL)
                output = GuardedBuffer(layout.size, OUTPUT_SENTINEL)
                copy_into = method(obj, 8, HR, PTR, U32, U32, PTR, U32, U32)
                copy_from = method(obj, 9, HR, PTR, U32, U32, U32, PTR, U32, U32)
                self.assertEqual(copy_into(obj, image.pointer, 0, 0, source.pointer, 512, 65536),
                                 NOT_IMPLEMENTED)
                self.assertEqual(copy_from(obj, output.pointer, 0, 0, 0, image.pointer, 512, 65536),
                                 NOT_IMPLEMENTED)
                image.verify(self)
                source.verify(self)
                output.verify(self)
    def test_guest_abi_and_suggestion(self):
        self.assertEqual((c.sizeof(TextureDesc), c.sizeof(MipOut), c.sizeof(PlaneOut), c.sizeof(LayoutOut)),
                         (56, 112, 1736, 6976))
        self.assertEqual((MipOut.bank_rotation.offset, PlaneOut.mips.offset, LayoutOut.plane.offset),
                         (80, 56, 24))
        self.assertEqual((TextureDesc.dimension.offset, TextureDesc.alignment.offset, TextureDesc.width.offset,
                          TextureDesc.height.offset, TextureDesc.array.offset, TextureDesc.mips.offset,
                          TextureDesc.format.offset, TextureDesc.samples.offset, TextureDesc.quality.offset,
                          TextureDesc.layout.offset, TextureDesc.flags.offset),
                         (0, 8, 16, 24, 28, 30, 32, 36, 40, 44, 48))
        desc = descriptor(TEXTURE_1D, 257, 1, 1, 0, R8_UNORM, 0)
        mode = U32(91)
        self.assertEqual(self.suggest(c.byref(desc), 0, c.byref(mode)), 0)
        self.assertEqual(mode.value, XBOX_LINEAR)
        mode.value = 91
        self.assertEqual(self.suggest(None, 0, c.byref(mode)), INVALID_ARGUMENT)
        self.assertEqual(mode.value, 91)
        self.assertEqual(self.suggest(c.byref(desc), 0, None), E_POINTER)
        desc.dimension = TEXTURE_2D
        self.assertEqual(self.suggest(c.byref(desc), 0, c.byref(mode)), 0)
        self.assertEqual(mode.value, XBOX_4KB_S)

    def test_guest_placement_hints_preserve_layout_for_each_dimension(self):
        examples = (
            (descriptor(TEXTURE_1D, 33, 1, 1, 1, R8_UNORM, 0), XBOX_LINEAR),
            (descriptor(TEXTURE_2D, 256, 128, 1, 1, R8_UNORM, 0), XBOX_4KB_S),
            (descriptor(TEXTURE_3D, 1, 1, 1, 1, RGBA8_UNORM, XBOX_4KB_S), XBOX_4KB_S),
            (descriptor(TEXTURE_3D, 9, 7, 5, 1, RGBA8_UNORM, XBOX_4KB_S), XBOX_4KB_S),
        )
        for desc, swizzle in examples:
            expected = bytes(self.get_layout(self.create_object(desc)))
            for flags in (0x00100000, 0x00200000, 0x00300000):
                with self.subTest(dimension=desc.dimension, width=desc.width, flags=hex(flags)):
                    desc.flags = flags
                    mode = U32()
                    self.assertEqual(self.suggest(c.byref(desc), 0, c.byref(mode)), 0)
                    self.assertEqual(mode.value, swizzle)
                    self.assertEqual(bytes(self.get_layout(self.create_object(desc))), expected)
            desc.flags |= 0x00400000
            out = PTR(1)
            self.assertEqual(self.create(c.byref(desc), c.byref(out)), NOT_IMPLEMENTED)
            self.assertFalse(out.value)

    def test_descriptor_errors(self):
        obj = PTR(1)
        self.assertEqual(self.create(None, c.byref(obj)), INVALID_ARGUMENT)
        self.assertFalse(obj.value)
        self.assertEqual(self.create(c.byref(descriptor()), None), E_POINTER)

        invalid_values = (
            ("width", 0), ("height", 0), ("array", 0), ("dimension", 0),
            ("dimension", TEXTURE_1D), ("format", 0), ("mips", 16),
            ("width", 1 << 32), ("samples", 4), ("quality", 1),
            ("layout", 0xDEADBEEF), ("flags", 0x80000000),
        )
        for field, value in invalid_values:
            with self.subTest(field=field, value=value):
                desc = descriptor()
                setattr(desc, field, value)
                obj = PTR(1)
                self.assertNotEqual(self.create(c.byref(desc), c.byref(obj)), 0)
                self.assertFalse(obj.value)

        for layout in (XBOX_4KB_S_X, 0x1FF):
            desc = descriptor(layout=layout)
            obj = PTR(1)
            self.assertEqual(self.create(c.byref(desc), c.byref(obj)), NOT_IMPLEMENTED)
            self.assertFalse(obj.value)

    def test_1d_array_explicit_and_automatic_layout(self):
        for layout in (0, XBOX_LINEAR):
            with self.subTest(layout=layout):
                self.check_roundtrip(descriptor(TEXTURE_1D, 513, 1, 2, 3, R8_UNORM, layout))

    def test_2d_array_odd_extents(self):
        for layout in (ROW_MAJOR, XBOX_LINEAR):
            with self.subTest(layout=layout):
                self.check_roundtrip(descriptor(TEXTURE_2D, 7, 5, 2, 3, RGBA8_UNORM, layout))

    def test_3d_mip_chain_with_depth_stride(self):
        self.check_roundtrip(descriptor(TEXTURE_3D, 9, 5, 3, 0, R8_UNORM, ROW_MAJOR))

    def test_block_compressed_small_mips(self):
        for fmt, width, height, layers in ((BC1_UNORM, 7, 5, 2), (BC3_UNORM, 5, 3, 1)):
            with self.subTest(fmt=fmt):
                self.check_roundtrip(descriptor(TEXTURE_2D, width, height, layers, 0, fmt, XBOX_LINEAR))

    def test_linear_depth_stencil_plane_isolation(self):
        desc = descriptor(TEXTURE_2D, 200, 64, 1, 1, 45, ROW_MAJOR)
        desc.flags = 2
        obj = self.create_object(desc)
        layout = self.get_layout(obj)
        self.assertEqual((layout.planes, layout.size, layout.alignment), (2, 81920, 256))
        depth, stencil = layout.plane[0], layout.plane[1]
        self.assertEqual((depth.usage, depth.element_bytes, depth.offset, depth.size), (7, 4, 0, 65536))
        self.assertEqual((stencil.usage, stencil.element_bytes, stencil.offset, stencil.size), (8, 1, 65536, 16384))
        image = GuardedBuffer(layout.size, IMAGE_SENTINEL)
        copy_into = method(obj, 8, HR, PTR, U32, U32, PTR, U32, U32)
        copy_from = method(obj, 9, HR, PTR, U32, U32, U32, PTR, U32, U32)
        for plane, width, pitch, start in ((0, 800, 1024, 0), (1, 200, 256, 65536)):
            row_pitch = width + 17
            source = GuardedBuffer(64 * row_pitch, INPUT_SENTINEL)
            output = GuardedBuffer(64 * row_pitch, OUTPUT_SENTINEL)
            for y in range(64):
                row = bytes((x + y * 17 + plane * 71) & 255 for x in range(width))
                source.write(y * row_pitch, row)
                image.expect(start + y * pitch, row)
                output.expect(y * row_pitch, row)
            self.assertEqual(copy_into(obj, image.pointer, plane, 0, source.pointer, row_pitch, 0), 0)
            image.verify(self)
            self.assertEqual(copy_from(obj, output.pointer, plane, 0, 0, image.pointer, row_pitch, 0), 0)
            output.verify(self)
            source.verify(self)
        offset = method(obj, 6, U64, U32, U32, U64, U32, U32, U32, c.POINTER(U32))
        self.assertEqual(offset(obj, 1, 0, 199, 63, 0, 0, None), 65536 + 63 * 256 + 199)

    def test_copy_and_offset_errors_leave_buffers_intact(self):
        desc = descriptor()
        obj = self.create_object(desc)
        expected = ExpectedLayout(desc)
        source = GuardedBuffer(512, INPUT_SENTINEL)
        image = GuardedBuffer(expected.size, IMAGE_SENTINEL)
        output = GuardedBuffer(512, OUTPUT_SENTINEL)
        copy_into = method(obj, 8, HR, PTR, U32, U32, PTR, U32, U32)
        copy_from = method(obj, 9, HR, PTR, U32, U32, U32, PTR, U32, U32)
        self.assertNotEqual(method(obj, 2, HR, c.POINTER(LayoutOut))(obj, None), 0)

        invalid_shapes = (
            (1, 0, 32, 160),
            (0, expected.subresource_count, 32, 160),
            (0, 0, 27, 160),
        )
        for plane, subresource, row, depth in invalid_shapes:
            with self.subTest(plane=plane, subresource=subresource, row=row, depth=depth):
                self.assertNotEqual(copy_into(obj, image.pointer, plane, subresource, source.pointer,
                                              row, depth), 0)
                self.assertNotEqual(copy_from(obj, output.pointer, plane, subresource, 0, image.pointer,
                                              row, depth), 0)
        self.assertNotEqual(copy_into(obj, None, 0, 0, source.pointer, 32, 160), 0)
        self.assertNotEqual(copy_into(obj, image.pointer, 0, 0, None, 32, 160), 0)
        self.assertNotEqual(copy_into(obj, image.pointer, 0, 0, image.pointer + expected.offsets[0], 32, 160), 0)
        self.assertNotEqual(copy_from(obj, None, 0, 0, 0, image.pointer, 32, 160), 0)
        self.assertNotEqual(copy_from(obj, output.pointer, 0, 0, 0, None, 32, 160), 0)
        self.assertNotEqual(copy_from(obj, output.pointer, 0, 0, 1, image.pointer, 32, 160), 0)
        source.verify(self)
        image.verify(self)
        output.verify(self)

        volume_desc = descriptor(TEXTURE_3D, 9, 5, 3, 0, R8_UNORM, ROW_MAJOR)
        volume = self.create_object(volume_desc)
        volume_image = GuardedBuffer(ExpectedLayout(volume_desc).size, IMAGE_SENTINEL)
        volume_into = method(volume, 8, HR, PTR, U32, U32, PTR, U32, U32)
        volume_from = method(volume, 9, HR, PTR, U32, U32, U32, PTR, U32, U32)
        self.assertNotEqual(volume_into(volume, volume_image.pointer, 0, 0, source.pointer, 16, 72), 0)
        self.assertNotEqual(volume_from(volume, output.pointer, 0, 0, 0, volume_image.pointer, 16, 72), 0)
        source.verify(self)
        volume_image.verify(self)
        output.verify(self)

        offset = method(obj, 6, U64, U32, U32, U64, U32, U32, U32, c.POINTER(U32))
        bit = U32(91)
        self.assertEqual(offset(obj, 1, 0, 0, 0, 0, 0, c.byref(bit)), 0)
        self.assertEqual(bit.value, 0)
        self.assertEqual(offset(obj, 0, expected.mip_count, 0, 0, 0, 0, None), 0)
        self.assertEqual(offset(obj, 0, 0, 0, 0, expected.layers, 0, None), 0)
        self.assertEqual(offset(obj, 0, 0, 0, 0, 0, 1, None), 0)

    def test_independent_lifetime_and_reference_count(self):
        desc = descriptor()
        other_desc = descriptor(TEXTURE_3D, 9, 5, 3, 0, R8_UNORM, ROW_MAJOR)
        first = self.create_object(desc)
        second = self.create_object(other_desc)
        self.assertNotEqual(first.value, second.value)
        self.assertEqual(method(first, 0, U32)(first), 2)
        try:
            self.assertEqual(self.get_layout(first).size, ExpectedLayout(desc).size)
        finally:
            self.assertEqual(method(first, 1, U32)(first), 1)
        self.assertEqual(method(first, 1, U32)(first), 0)
        first.value = None
        self.assertEqual(self.get_layout(second).size, ExpectedLayout(other_desc).size)
        self.assertEqual(method(second, 1, U32)(second), 0)
        second.value = None


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("dll_directory", type=Path)
    DIRECTORY = parser.parse_args().dll_directory.resolve(strict=True)
    unittest.main(argv=[__file__], verbosity=2)
