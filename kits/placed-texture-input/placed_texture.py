from dataclasses import dataclass
from pathlib import Path
import struct
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "compat-abi"))
from check_abi import TextureDesc

WIDTH = 256
HEIGHT = 128
TEXTURE_2D = 3
SRV_TEXTURE_2D = 4
R8_UNORM = 61
STANDARD_4K = 0x105
PLACEMENT_HINTS = 0x00300000
DEFAULT_COMPONENT_MAPPING = 0x1688
MICRO_TILE = 16
BLOCK = 64
BLOCK_BYTES = 0x1000
BLOCKS_PER_ROW = WIDTH // BLOCK
TILED_BYTES = WIDTH * HEIGHT
VIEW_BYTES = 48
GENERATIONS = (0, 1)

BLOCK_ADDRESS_BITS = (
    ("x", 0), ("x", 1), ("x", 2), ("x", 3), ("y", 0), ("y", 1), ("y", 2), ("y", 3),
    ("y", 4), ("x", 4), ("y", 5), ("x", 5),
)


@dataclass(frozen=True)
class Sample:
    x: int
    y: int
    value: int

    @property
    def uv(self):
        return (self.x + 0.5) / WIDTH, (self.y + 0.5) / HEIGHT

    @property
    def unorm(self):
        return self.value / 255


def texel(x, y, generation=0):
    wave = x * x + 3 * x * y + 7 * y * y + 17 * x + 29 * y
    return 2 + (wave + 129 * (x // BLOCK) + 97 * (y // BLOCK) + 113 * generation) % 251


def linear(generation=0, pitch=WIDTH, fill=0):
    if pitch < WIDTH:
        raise ValueError("the row pitch is smaller than a row")
    padding = bytes([fill]) * (pitch - WIDTH)
    return b"".join(bytes(texel(x, y, generation) for x in range(WIDTH)) + padding for y in range(HEIGHT))


def tiled_offset(x, y):
    if not (0 <= x < WIDTH and 0 <= y < HEIGHT):
        raise ValueError("the texel is outside the texture")
    axes = {"x": x, "y": y}
    inside = sum((axes[axis] >> bit & 1) << position
                 for position, (axis, bit) in enumerate(BLOCK_ADDRESS_BITS))
    return (y // BLOCK * BLOCKS_PER_ROW + x // BLOCK) * BLOCK_BYTES + inside


def tiled(generation=0):
    image = bytearray(TILED_BYTES)
    for y in range(HEIGHT):
        for x in range(WIDTH):
            image[tiled_offset(x, y)] = texel(x, y, generation)
    return bytes(image)


def samples(generation=0):
    def edges(extent):
        inner = (edge + side for step in (MICRO_TILE, BLOCK, 2 * BLOCK, 3 * BLOCK)
                 if step < extent for edge, side in ((step, -1), (step, 0)))
        return sorted({0, extent - 1, *inner})

    return tuple(Sample(x, y, texel(x, y, generation)) for y in edges(HEIGHT) for x in edges(WIDTH))


def mismatches(rows, generation=0, pitch=WIDTH):
    if len(rows) < pitch * (HEIGHT - 1) + WIDTH:
        raise ValueError("the image is shorter than the texture")
    return [(x, y) for y in range(HEIGHT) for x in range(WIDTH)
            if rows[y * pitch + x] != texel(x, y, generation)]


def sample_mismatches(rows, generation=0, pitch=WIDTH):
    return [(sample.x, sample.y) for sample in samples(generation)
            if rows[sample.y * pitch + sample.x] != sample.value]


def resource(flags=PLACEMENT_HINTS, layout=STANDARD_4K, padding=0xCD):
    desc = TextureDesc.from_buffer_copy(bytes([padding]) * 56)
    desc.dimension, desc.alignment = TEXTURE_2D, 0
    desc.width, desc.height, desc.array, desc.mips = WIDTH, HEIGHT, 1, 1
    desc.format, desc.samples, desc.quality = R8_UNORM, 1, 0
    desc.layout, desc.flags = layout, flags
    return desc


def view(address, padding=0xCD):
    unused = int.from_bytes(bytes([padding]) * 4, "little")
    return struct.pack("<10IQ", R8_UNORM, SRV_TEXTURE_2D, DEFAULT_COMPONENT_MAPPING, unused,
                       0, 1, 0, 0, unused, unused, address)
