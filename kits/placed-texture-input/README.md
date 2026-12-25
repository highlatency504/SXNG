# Placed texture input

A synthetic texture for checking shader resource views placed at a guest address. The kit provides the source image in guest layout, the samples a shader must return, the bytes of both descriptions and CPU checks of the memory that backs the view.

The checks need Windows x64 and Python 3.13. Build `sxng-xg-xs` and `sxng-xmem` in the product workspace, then pass the directory that contains `xg_xs.dll` and `xmem.dll`:

```powershell
python -B kits/placed-texture-input/check.py $binaries
```

The device check also needs the matching Release engine build and a Windows D3D12 hardware adapter. It copies a placed descriptor into a shader-visible heap, samples every texel on the GPU and executes the same list again after the source address is remapped. It also checks that a misaligned address and an unmapped read fail before GPU work is submitted. The same recipe checks volume uploads with one voxel and a five-slice volume with distinct data at each coordinate. Cube sampling covers all faces of a 1 × 1 cube, a 9 × 9 cube, a two-cube array and two selected cubes inside a three-cube texture. The 2D array cases read a full six-layer texture, eight consecutive layers of a 13-layer texture and a single selected layer. The shaders report the dimensions and texel values through readback. Invalid ranges and non-square cubes preserve the descriptor already in the heap.

The 1D case reads a 256-texel linear sRGB texture. It compares all 256 GPU results against a committed sRGB texture uploaded directly through the desktop copy path on the same adapter. A 1D declaration with more than one row preserves the existing descriptor.

The addressed-resource case creates a linear 2D texture with seven mip levels, uses a resource SRV and verifies a distinct sample from every level. Executing the same list after replacing the mapped pages must produce the new sample values and preserve the resource's guest address.

Placed 2D views verify the same full chain and a three-level range starting at mip 2. A tiled 2D array view selects layers 1 through 3 and mips 1 and 2, and the compute readback checks every selected layer and level. A six-level volume verifies the reported width and depth and the last voxel of each of three selected mips. A rejected range leaves the existing descriptor intact.

```powershell
python -B kits/placed-texture-input/gpu_check.py $binaries
```

## Image

`placed_texture.py` generates a 256 × 128 `R8_UNORM` texture with one mip and one layer. Values stay between 2 and 252, so cleared memory and a saturated sample never match. Every row, column, 16 × 16 micro tile and 64 × 64 block is unique, and the four corners differ. Generation 1 changes every texel of generation 0 and serves as the updated source.

Layout `0x105` stores 4 KiB standard blocks. The image has four blocks per row and two block rows, or 32 KiB with 4 KiB alignment. From bit 0 upwards, the address inside a block takes these coordinate bits:

`x0 x1 x2 x3 y0 y1 y2 y3 y4 x4 y5 x5`

The generator evaluates this equation itself. The checks compare it with `xg_xs.dll` for all 32,768 texels, then tile and untile both generations with different row pitches.

## Descriptions

| Resource field | Value |
| --- | --- |
| Dimension, alignment | 2D, 0 |
| Width, height, layers, mips | 256, 128, 1, 1 |
| Format, samples | `R8_UNORM` (61), 1 |
| Layout, flags | `0x105`, placement hints `0x00300000` |

| View bytes | Value |
| --- | --- |
| 0–11 | Format 61, `TEXTURE2D` (4), default component mapping `0x1688` |
| 16–31 | Most detailed mip 0, one mip, plane 0, minimum LOD 0.0 |
| 40–47 | Guest address |

`resource()` and `view()` fill the padding and the inactive union bytes with a chosen value. An adapter must accept any value there. The placement hints do not affect the layout. The kit clears them before it asks `xg_xs.dll` for a plan.

## Mapping and lifetime

| Case | Expected result |
| --- | --- |
| Page start, block inside a page, or a range crossing two separate frames | The image is restored and the bytes around it stay unchanged |
| One page of the range missing | The read fails with `E_INVALIDARG` and writes nothing; mapping the page again restores the image |
| Unmapped page outside the range | No effect |
| Frames replaced at the same address | The view reads the new frames |
| One frame replaced, or both frames exchanged | The samples report the damage |
| Source updated through another mapping | A captured copy keeps generation 0; the next capture returns generation 1 |
| Frame retired while mapped | Contents remain until the page is unmapped |
| Reservation released | The read fails with `E_INVALIDARG` |

The view holds an address and does not own its pages. These cases capture the memory when the work would be submitted. They describe `xmem.dll` and `xg_xs.dll`; the device entry point, GPU ordering and descriptor copies need the native test.

## Native sampling test

1. Map 32 KiB, write `tiled(0)` and create the view from `resource()` and `view(address)`.
2. Copy the descriptor to a shader-visible heap, load every texel and pass the rows to `mismatches`. The result must be empty.
3. If the test reads selected points instead, use `samples()`: 60 texels at the corners and on both sides of micro tile and block boundaries. Each has its integer value, normalized value and texel centre.
4. Write `tiled(1)` after the first submission completes, submit again and compare with generation 1.
5. Repeat with a missing page and with a range that crosses two frames.

`sample_mismatches` detects reversed or shifted rows and columns, a wrong pitch, tiled bytes used as rows, exchanged axes, any two exchanged blocks, any missing block and old contents. A single damaged texel needs the full comparison.
