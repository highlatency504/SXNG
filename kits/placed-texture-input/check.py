import argparse
import ctypes as c
import hashlib
from itertools import combinations
from pathlib import Path
import struct
import unittest

import placed_texture as texture
import check_xmem as memory
from check_abi import HR, INVALID_ARGUMENT, OUT, PTR, TextureDesc, U32, U64, bind
from check_xg import GuardedBuffer, LayoutOut, method

DIRECTORY = None
PAGE = memory.PAGE_BYTES
SENTINEL = 0xE7
DIGESTS = {
    0: ("6eca30f1c46587d5c91ebf8b4266df85a674a5b5c32068e065cb1ee6528c21c8",
        "48caf53c2d3a3aeca3b1a8f7e3e080a86fa2301c78815ac3a360c2c57c2ee975"),
    1: ("bd706d5f18f40e698334aad6e2d693b9c327f5086ffed88f897df792f2740008",
        "2bd98966153fa9a70587b29d074745b8d79fb141eeb6c6a086d10e901d00f3d0"),
}


def untile(image):
    return bytes(image[texture.tiled_offset(x, y)]
                 for y in range(texture.HEIGHT) for x in range(texture.WIDTH))


def grid(image, size):
    rows = [image[start:start + texture.WIDTH] for start in range(0, texture.TILED_BYTES, texture.WIDTH)]
    return [b"".join(row[x:x + size] for row in rows[y:y + size])
            for y in range(0, texture.HEIGHT, size) for x in range(0, texture.WIDTH, size)]


class PatternCheck(unittest.TestCase):
    def test_images_match_their_recorded_digests(self):
        for generation, expected in DIGESTS.items():
            with self.subTest(generation=generation):
                images = texture.linear(generation), texture.tiled(generation)
                self.assertEqual(tuple(hashlib.sha256(image).hexdigest() for image in images), expected)
                self.assertEqual(untile(images[1]), images[0])

    def test_every_row_column_tile_and_block_is_distinct(self):
        for generation in texture.GENERATIONS:
            image = texture.linear(generation)
            corners = {image[y * texture.WIDTH + x] for x in (0, texture.WIDTH - 1) for y in (0, texture.HEIGHT - 1)}
            self.assertEqual(len(corners), 4)
            self.assertEqual(len({image[y * texture.WIDTH:(y + 1) * texture.WIDTH]
                                  for y in range(texture.HEIGHT)}), texture.HEIGHT)
            self.assertEqual(len({image[x::texture.WIDTH] for x in range(texture.WIDTH)}), texture.WIDTH)
            for size in (texture.MICRO_TILE, texture.BLOCK):
                tiles = grid(image, size)
                self.assertEqual(len(set(tiles)), len(tiles))
            self.assertFalse({0, 255} & set(image))
        self.assertTrue(all(old != new for old, new in zip(texture.linear(0), texture.linear(1))))

    def test_samples_separate_both_sides_of_each_boundary(self):
        for generation in texture.GENERATIONS:
            for edge in range(texture.BLOCK, texture.WIDTH, texture.BLOCK):
                for y in range(texture.HEIGHT):
                    self.assertNotEqual(texture.texel(edge - 1, y, generation), texture.texel(edge, y, generation))
            points = {(point.x, point.y): point for point in texture.samples(generation)}
            self.assertEqual(len(points), 60)
            for (x, y), point in points.items():
                for neighbor in ((x + 1, y), (x, y + 1), (x + 1, y + 1), (x - 1, y + 1)):
                    if neighbor in points:
                        self.assertNotEqual(point.value, points[neighbor].value, (x, y, neighbor))
                u, v = point.uv
                self.assertEqual((int(u * texture.WIDTH), int(v * texture.HEIGHT)), (x, y))
                self.assertEqual(round(point.unorm * 255), point.value)

    def test_samples_reveal_wrong_transfers(self):
        image, stored = texture.linear(), texture.tiled()
        width, height, block = texture.WIDTH, texture.HEIGHT, texture.BLOCK_BYTES
        rows = [image[start:start + width] for start in range(0, len(image), width)]
        faults = {
            "tiled bytes used as rows": stored,
            "rows reversed": b"".join(reversed(rows)),
            "columns reversed": b"".join(row[::-1] for row in rows),
            "one row late": b"".join(rows[-1:] + rows[:-1]),
            "one column late": b"".join(row[-1:] + row[:-1] for row in rows),
            "half pitch": (image[::2] + image[1::2]),
            "axes exchanged in each block": bytes(
                image[(y & ~63 | x & 63) * width + (x & ~63 | y & 63)]
                for y in range(height) for x in range(width)),
            "previous contents": texture.linear(1),
            "cleared": bytes(len(image)),
        }
        for first, second in combinations(range(len(stored) // block), 2):
            swapped = bytearray(stored)
            swapped[first * block:(first + 1) * block] = stored[second * block:(second + 1) * block]
            swapped[second * block:(second + 1) * block] = stored[first * block:(first + 1) * block]
            faults[f"blocks {first} and {second} exchanged"] = untile(swapped)
        for index in range(len(stored) // block):
            missing = bytearray(stored)
            missing[index * block:(index + 1) * block] = bytes(block)
            faults[f"block {index} missing"] = untile(missing)
        self.assertEqual(texture.sample_mismatches(image), [])
        for name, fault in faults.items():
            with self.subTest(fault=name):
                self.assertTrue(texture.sample_mismatches(fault))

    def test_descriptions_keep_unused_bytes_apart_from_the_contract(self):
        address = 0x0000123456789000
        for padding in (0x00, 0xCD):
            word = int.from_bytes(bytes([padding]) * 4, "little")
            with self.subTest(padding=padding):
                resource = bytes(texture.resource(padding=padding))
                self.assertEqual(struct.unpack("<14I", resource),
                                 (3, word, 0, 0, 256, 0, 128, 0x00010001, 61, 1, 0, 0x105, 0x00300000, word))
                view = texture.view(address, padding)
                self.assertEqual(len(view), texture.VIEW_BYTES)
                self.assertEqual(struct.unpack("<12I", view),
                                 (61, 4, 0x1688, word, 0, 1, 0, 0, word, word, 0x56789000, 0x1234))


class NativeCase(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.xg = c.WinDLL(str(DIRECTORY / "xg_xs.dll"), use_last_error=True)
        memory.XMEM = c.WinDLL(str(DIRECTORY / "xmem.dll"), use_last_error=True)
        cls.create = bind(cls.xg, "XGCreateTextureComputer", HR, c.POINTER(TextureDesc), OUT)
        cls.read = bind(memory.XMEM, "SxngReadGraphicsRange", HR, c.c_size_t, c.c_size_t, PTR)

    def plan(self, layout=texture.STANDARD_4K):
        plan = PTR()
        self.assertEqual(self.create(c.byref(texture.resource(flags=0, layout=layout)), c.byref(plan)), 0)
        self.addCleanup(lambda: method(plan, 1, U32)(plan))
        return plan

    def to_rows(self, plan, image, pitch=texture.WIDTH):
        self.assertEqual(len(image), texture.TILED_BYTES)
        source = c.create_string_buffer(image, len(image))
        rows = GuardedBuffer(pitch * texture.HEIGHT, SENTINEL)
        copy = method(plan, 9, HR, PTR, U32, U32, U32, PTR, U32, U32)
        self.assertEqual(copy(plan, rows.pointer, 0, 0, 0, c.addressof(source), pitch, pitch * texture.HEIGHT), 0)
        return rows


class LayoutCheck(NativeCase):
    def test_plan_describes_eight_standard_blocks(self):
        for layout in (texture.STANDARD_4K, 0):
            with self.subTest(layout=layout):
                plan, layout_out = self.plan(layout), LayoutOut()
                self.assertEqual(method(plan, 2, HR, c.POINTER(LayoutOut))(plan, c.byref(layout_out)), 0)
                self.assertEqual((layout_out.size, layout_out.alignment, layout_out.mips, layout_out.planes),
                                 (texture.TILED_BYTES, texture.BLOCK_BYTES, 1, 1))
                mip = layout_out.plane[0].mips[0]
                self.assertEqual((mip.offset, mip.pitch_bytes, mip.in_tail), (0, texture.WIDTH, 0))
                self.assertEqual(tuple(mip.padded)[:2], (texture.WIDTH, texture.HEIGHT))

    def test_every_texel_offset_matches_the_independent_equation(self):
        plan = self.plan()
        offset = method(plan, 6, U64, U32, U32, U64, U32, U32, U32, c.POINTER(U32))
        seen = set()
        for y in range(texture.HEIGHT):
            for x in range(texture.WIDTH):
                native = offset(plan, 0, 0, x, y, 0, 0, None)
                self.assertEqual(native, texture.tiled_offset(x, y), (x, y))
                seen.add(native)
        self.assertEqual(seen, set(range(texture.TILED_BYTES)))

    def test_tile_and_untile_reproduce_both_images(self):
        plan = self.plan()
        copy = method(plan, 8, HR, PTR, U32, U32, PTR, U32, U32)
        for generation in texture.GENERATIONS:
            for pitch in (texture.WIDTH, 320):
                with self.subTest(generation=generation, pitch=pitch):
                    source = texture.linear(generation, pitch, 0xFF)
                    image = GuardedBuffer(texture.TILED_BYTES, SENTINEL)
                    self.assertEqual(copy(plan, image.pointer, 0, 0, source, pitch, len(source)), 0)
                    image.expect(0, texture.tiled(generation))
                    image.verify(self)
                    rows = self.to_rows(plan, texture.tiled(generation), pitch)
                    rows.expect(0, texture.linear(generation, pitch, SENTINEL))
                    rows.verify(self)

    def test_a_corrupted_byte_changes_only_its_texel(self):
        plan, stored = self.plan(), texture.tiled()
        for x, y in ((0, 0), (63, 63), (64, 0), (0, 64), (255, 127), (129, 77)):
            with self.subTest(x=x, y=y):
                damaged = bytearray(stored)
                damaged[texture.tiled_offset(x, y)] ^= 0x80
                rows = self.to_rows(plan, bytes(damaged))
                self.assertEqual(texture.mismatches(c.string_at(rows.pointer, texture.TILED_BYTES)), [(x, y)])


class MappingCheck(NativeCase):
    PLACEMENTS = {"page start": 0, "block inside a page": 3 * texture.BLOCK_BYTES,
                  "page crossing": PAGE - 3 * texture.BLOCK_BYTES}

    def setUp(self):
        self.base = memory.reserve_graphics(2)
        self.reserved = True
        self.addCleanup(self.release_reservation)
        self.frames = memory.physical_frames(4)
        self.addCleanup(lambda: self.assertTrue(memory.release_frames(self.frames)))
        self.map(3, 1)
        self.addCleanup(self.unmap)
        self.native_plan = self.plan()

    def release_reservation(self):
        if self.reserved:
            self.reserved = False
            self.assertTrue(memory.release_placeholder(self.base, 2))

    def unmap(self):
        if self.reserved:
            self.assertEqual(memory.map_frames(self.base, 2), self.base)

    def map(self, *indices, first=0):
        address = self.base + first * PAGE
        pages = (memory.SIZE_T * len(indices))(*(self.frames[index] for index in indices))
        self.assertEqual(memory.map_frames(address, len(indices), pages), address)

    def store(self, address, generation):
        c.memmove(address, texture.tiled(generation), texture.TILED_BYTES)

    def snapshot(self, address):
        image = GuardedBuffer(texture.TILED_BYTES, SENTINEL)
        status = self.read(address, texture.TILED_BYTES, image.pointer)
        if status != 0:
            image.verify(self)
            return status, None
        return status, c.string_at(image.pointer, texture.TILED_BYTES)

    def assert_contents(self, address, generation):
        status, image = self.snapshot(address)
        self.assertEqual(status, 0)
        rows = c.string_at(self.to_rows(self.native_plan, image).pointer, texture.TILED_BYTES)
        self.assertEqual(texture.mismatches(rows, generation), [])

    def assert_missing(self, address):
        self.assertEqual(self.snapshot(address), (INVALID_ARGUMENT, None))

    def test_mapped_placements_restore_the_image(self):
        for name, offset in self.PLACEMENTS.items():
            with self.subTest(placement=name):
                address = self.base + offset
                self.assertEqual(address % texture.BLOCK_BYTES, 0)
                c.memset(self.base, SENTINEL, 2 * PAGE)
                self.store(address, 0)
                self.assert_contents(address, 0)
                self.assertEqual(c.string_at(self.base, offset), bytes([SENTINEL]) * offset)
                rest = 2 * PAGE - offset - texture.TILED_BYTES
                self.assertEqual(c.string_at(address + texture.TILED_BYTES, rest), bytes([SENTINEL]) * rest)

    def test_a_missing_page_fails_without_partial_output(self):
        address = self.base + self.PLACEMENTS["page crossing"]
        self.store(address, 0)
        for missing, frame in ((0, 3), (1, 1)):
            with self.subTest(missing=missing):
                page = self.base + missing * PAGE
                self.assertEqual(memory.map_frames(page, 1), page)
                self.assert_missing(address)
                self.map(frame, first=missing)
                self.assert_contents(address, 0)

    def test_only_the_texture_range_must_be_mapped(self):
        self.store(self.base, 0)
        second = self.base + PAGE
        self.assertEqual(memory.map_frames(second, 1), second)
        self.assert_contents(self.base, 0)
        last = second - texture.TILED_BYTES
        self.store(last, 1)
        self.assert_contents(last, 1)
        self.assert_missing(last + texture.BLOCK_BYTES)

    def test_a_view_address_follows_the_current_mapping(self):
        address = self.base + self.PLACEMENTS["page crossing"]
        self.store(address, 0)
        self.map(0, 2)
        self.store(address, 1)
        self.assert_contents(address, 1)
        self.map(3, 1)
        self.assert_contents(address, 0)
        self.map(2, first=1)
        status, image = self.snapshot(address)
        self.assertEqual(status, 0)
        split = PAGE - self.PLACEMENTS["page crossing"]
        self.assertEqual(image, texture.tiled(0)[:split] + texture.tiled(1)[split:])
        rows = c.string_at(self.to_rows(self.native_plan, image).pointer, texture.TILED_BYTES)
        self.assertTrue(texture.sample_mismatches(rows, 0))
        self.assertTrue(texture.sample_mismatches(rows, 1))

    def test_pages_in_the_wrong_order_are_visible(self):
        address = self.base + self.PLACEMENTS["page crossing"]
        c.memset(self.base, SENTINEL, 2 * PAGE)
        self.store(address, 0)
        self.map(1, 3)
        status, image = self.snapshot(address)
        self.assertEqual(status, 0)
        rows = c.string_at(self.to_rows(self.native_plan, image).pointer, texture.TILED_BYTES)
        self.assertTrue(texture.sample_mismatches(rows))

    def test_a_captured_image_ignores_later_updates(self):
        self.store(self.base, 0)
        status, before = self.snapshot(self.base)
        self.assertEqual(status, 0)
        self.map(3, first=1)
        self.store(self.base + PAGE, 1)
        self.assertEqual(before, texture.tiled(0))
        self.assert_contents(self.base, 1)

    def test_retired_frames_last_until_they_are_unmapped(self):
        self.store(self.base, 0)
        self.assertTrue(memory.release_frames((memory.SIZE_T * 1)(self.frames[3])))
        self.assert_contents(self.base, 0)
        self.assertEqual(memory.map_frames(self.base, 1), self.base)
        self.assert_missing(self.base)

    def test_a_released_reservation_ends_the_view(self):
        self.store(self.base, 0)
        self.unmap()
        self.assert_missing(self.base)
        self.release_reservation()
        self.assert_missing(self.base)


def main():
    parser = argparse.ArgumentParser(description="Check the placed texture input and its expected samples.")
    parser.add_argument("directory", type=Path, help="directory that contains xg_xs.dll and xmem.dll")
    args = parser.parse_args()
    global DIRECTORY
    DIRECTORY = args.directory.resolve(strict=True)
    loader = unittest.TestLoader()
    suite = unittest.TestSuite(loader.loadTestsFromTestCase(case)
                               for case in (PatternCheck, LayoutCheck, MappingCheck))
    result = unittest.TextTestRunner(verbosity=2).run(suite)
    return 0 if result.wasSuccessful() else 1


if __name__ == "__main__":
    raise SystemExit(main())
