# SXNG first-frame laboratory

This kit drives a synthetic first frame through the guest graphics ABI of the D3D12.X adapter and the presentation module. Each phase is a separate case, so the report shows which capabilities already work end to end and the exact entry point where integration stops.

## Reproduction

Build the product engine in Release with the presentation module and pass its output directory. The run needs Windows x64, a hardware D3D12 adapter, an interactive desktop and Python 3.13. Reserve the GPU before running.

```powershell
python -B kits/first-frame/check.py $release
python -B kits/first-frame/check.py $release --require-frame
python -B kits/first-frame/check.py $release --require-frame --require-vrs --require-depth-bounds
```

The default run passes when every available phase passes and lists each pending phase with the entry point that raised the unsupported-slot diagnostic `0xE0535801`. With `--require-frame`, a pending phase fails the run. Use it to accept the integrated first frame.

The kit reuses the device, resource, descriptor and command helpers of [`kits/compat-abi`](../compat-abi/).

## Phases

| Phase | Workload | Acceptance |
| --- | --- | --- |
| F01 | A compute shader writes a 64x40 R8G8B8A8 pattern through a typed texture UAV on a guest direct list. | The texture copied to a readback buffer matches the pattern for every texel. |
| F02 | A guest render target view clears the same kind of texture, then clears a rectangle with a second color. | Every texel matches the expected color. |
| F03 | The presentation module creates a hidden window in the same process as the adapter. | Creation, the window handle and destruction succeed. |
| F04 | The guest direct queue clears both halves of a texture, submits the list with an origin token and presents one full-surface 72-byte plane. | Every captured window RGB pixel matches the expected two-color result after the guest releases the source. Missing plane pointers and unsupported plane counts return explicit errors. |
| F05 | The guest device creates a graphics pipeline from a legacy description and a console-numbered stream, binds an RTV and a shader-visible tint buffer, and draws a clipped triangle with synthetic DirectX bytecode. | Both pipelines match the expected color of every pixel after the fence. The guest releases the pipeline, RTV heap and target before retirement. An empty description fails with a cleared output. |
| F06 | The direct list selects default shading and depth order and sets a quad mask equivalent to its pipeline mask. A completion write and a 64-bit value wait separate the setup and draw. | The pixels match F05 without rebinding guest state. An unsupported depth order or a change to quad coverage raises a diagnostic before execution. |
| F07 | A value wait separates the two fills in F04. A second CPU thread calls `PresentX` while the suffix is blocked. | Presentation and the guest fence stay pending until the CPU releases the wait. The displayed pixels then match F04. |
| F08 | A compute shader writes the F01 pattern. Grouped texture barriers transition the surface to a render target, then through compute-accessible generic read to a copy source. | A rectangle drawn between the barriers replaces the expected pixels. Every pixel outside that rectangle retains the shader's output. A malformed group is rejected before recording. |
| F09 | A global group and a whole-buffer group separate two GPU copies to the same destination. | Readback contains the second copy byte for byte. A buffer barrier with a partial range reports a diagnostic. |
| F10 | The guest submits the F04 frame with an origin token and extended submission option word 3. | The fence completes and the frame matches F04 pixel for pixel. Option word 4 reports a diagnostic before execution. |
| F11 | The guest creates an addressed 2560×1440 RGBA16 float texture in unordered-access layout, writes it through a UAV and clears a subrectangle through an RTV. | The resource reports the guest address and both capabilities. The GPU readback preserves the expected half-float texels from both operations. |
| F12 | The guest writes a typed R32_UINT texture through a UAV. The addressed texture uses guest storage layout `0x102` and has no render-target flag. | The guest descriptor preserves the storage layout and address. The GPU readback matches all 32 unsigned integer texels. |
| F13 | The guest creates an addressed R8_UINT render target with UAV support and placement flags `0x00c00000`, then writes it through the UAV. | The guest descriptor preserves the flags and address. The GPU readback matches all 32 unsigned integer texels. |
| F14 | The guest creates an addressed typeless depth-stencil target in shader-resource layout with flags `0x04800000`. It transitions to depth write, clears both planes, then reads them through the reported footprints. | The guest descriptor preserves the flags and address. Every texel has the expected floating-point depth and stencil byte. |
| F15 | With `--require-vrs`, three draws use 1×1, 2×2 across a value wait, and an explicit return from 2×2 to 1×1 across a wait. | Pixel coordinates read back at full resolution for the first and third draws. The second draw shades the tested 2×2 blocks uniformly on the GPU. |
| F16 | With `--require-depth-bounds`, four draws test different depth intervals after a value wait with separate depth values in the left and right halves. | Color readback confirms that the relevant half draws for a restricted range or NaN lower bound, an inverted range rejects the whole draw, and the default range draws both halves. |
| F17 | A three-vertex rectangle draws through the legacy and stream pipeline entry points after a list split. | Readback matches both triangles of the clipped rectangle, including interpolated coordinates and a flat integer attribute. |
| F18 | A triangle uses committed and XMem-backed vertex streams across a list split. The guest releases the committed resource and updates the XMem bytes or clears its slot. | The output matches the reference triangle in both cases. Invalid descriptors and out-of-range slot updates leave the valid bindings active. |

F04 exercises presentation and F05 exercises the raster pipeline and color readback. Guest-native shader translation and game rendering are tracked separately.
