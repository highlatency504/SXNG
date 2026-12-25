# XG texture layouts and transfers

`xg_xs.dll` exposes guest texture layout queries and CPU conversion between tiled and linear data. The native backend derives address equations from the pinned [AMD Address Library](https://github.com/GPUOpen-Drivers/pal/tree/c5e800072a32f68b6ccc4422936d96167c6e0728/src/core/imported/addrlib). SXNG owns ABI validation, immutable layout plans, object lifetimes and copy bounds. See [vendor provenance](../Engine/compat/xg-xs/vendor/addrlib/PROVENANCE.md) for revision and MIT notices.

| API | Contract |
| --- | --- |
| XGSuggestSwizzleMode | Reads a 56-byte descriptor. Encodes the selected mode as 0x100 OR mode; automatic selection uses linear for 1D, mode 5 for ordinary textures, 24 for depth and 27 for render targets. |
| XGCreateTextureComputer | Creates an immutable plane plan with one initial reference and a null output on failure. |
| SxngTextureStorage | Reports byte capacity and alignment. The storage query accepts 2×, 4× and 8× multisampled 2D color or depth layouts with one mip and zero sample quality. |
| Slots 0, 1, 2 | Retain, release and describe the 0x1B40-byte plan (0x6C8 bytes per plane and 0x70 per mip). |
| Slot 6 | Returns byte offset in format elements, including BC blocks. Optional bit index is zero. Zero may also indicate an invalid operation. |
| Slots 8, 9 | Copies to and from tiled data with explicit byte pitches; subresource index is mip + arraySlice * mipCount. Volume transfers operate across the active depths of a mip. |
| Slot 10 | Reports 64 KiB tile geometry for supported thin layouts. Volume, multiple-plane and mip tails spanning more than two slices return an error. |

Zero requested mips selects the full chain. Dimensions, formats, flags, alignment and sample counts are validated. Linear row pitch aligns to 256 bytes. Copies preserve padding, inactive planes and unrelated subresources. The CPU backend uses GFX10.3 Navi21 with one pipe and 256-byte interleave. Supported non-XOR modes are 1, 2, 5, 6, 9 and 10; supported thick modes are 5 and 9. Modes 24 and 27 currently provide geometry queries only, with single sampling and non-BC formats.

The layout APIs accept guest placement hints in bits `0x00300000` on 1D, 2D and 3D textures. These bits leave the swizzle and the byte footprint unchanged. The native layout still uses the render-target and depth-stencil flags when selecting a mode. Other unknown resource flags return `E_NOTIMPL`.

Multisampled allocation queries account for the hardware sample count in each plane. The texture computer and CPU conversion operations still require a single sample.

## Format metadata

The format classifier uses the named DXGI constants exposed by the Windows bindings. Uncompressed formats derive element size from component widths, while BC1 and BC4 use 8-byte blocks and BC2, BC3, BC5, BC6H and BC7 use 16-byte blocks. BC blocks cover 4 × 4 texels. Formats 5–8 (96 bits per texel), subsampled formats and video formats remain outside the supported layout subset. See the [DXGI format specification](https://learn.microsoft.com/en-us/windows/win32/api/dxgiformat/ne-dxgiformat-dxgi_format) and [Direct3D block compression](https://learn.microsoft.com/en-us/windows/win32/direct3d11/texture-block-compression-in-direct3d-11).

The supported guest depth-stencil layouts model depth and stencil as separate planes. Depth uses four bytes for the 24-bit and 32-bit families and two bytes for the 16-bit guest family. Stencil uses one byte. The two packed guest float formats occupy four bytes per texel. The identifiers 116–120 are guest extensions outside the desktop DXGI enum, documented by [Microsoft DirectXTex](https://github.com/microsoft/DirectXTex/blob/main/Texdiag/texdiag.cpp). The current layout contract models extended depth aliases using the corresponding two-plane format family. See [Direct3D 12 subresources](https://learn.microsoft.com/en-us/windows/win32/direct3d12/subresources).

## Ownership

The texture plan is immutable under atomic reference counting. The caller retains the object and provides live buffers big enough for the complete layout and active rows and depths. Copy validation checks arithmetic range, dimensions, pitches and non-overlap. Native equation contexts are per-thread and release resources at thread exit.

The Graphics suite covers linear and tiled arrays, volume textures, BC blocks, pitches, mip tails, layout offsets, error handling and byte-exact guarded copies. The native large-memory regression checks micro-tiled offsets crossing 4 GiB using sparse virtual reservation. See [verification](VERIFICATION.md) and the [lab kit](https://github.com/highlatency504/SXNG/tree/lab/kits/compat-abi).
