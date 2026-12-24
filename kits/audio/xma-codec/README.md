# XMA2 codec verification

Run the check after building the optional codec runtime using the product's `Engine/compat/acphal/native/xma_codec/build.ps1` recipe.

```powershell
./check.ps1 -Runtime <codec-build/runtime> -ProductRoot <product-checkout>
```

The kit uses Python's standard library and the pinned Rust compiler on Windows x64. It exercises the real shared-library plugin and compiles a standalone harness against the actual product loader. Generated packet bytes and temporary executables remain outside Git.

## Independent silent packet

`fixture.py` generates one 2048-byte MSB-first packet, with a six-bit frame-start count, fifteen-bit continuation length and the remaining packet header fields. The default packet contains sixteen complete 512-sample frames. Each frame has a fifteen-bit length prefix, a single full-size subframe, no trim, no extended subframe fields and no transmitted coefficients. Mono frames are 31 bits. Stereo frames are 36 bits with no channel postprocessing or decorrelation transform. The more-frames flag is set for every frame except the last. The remainder of the packet is padding.

```python
from fixture import silent_packet, NORMAL_FRAMES, DRAINED_FRAMES

packet = silent_packet(channels=2)
```

The fixture follows the frame and packet parsing contract in the [public FFmpeg XMA2 decoder](https://ffmpeg.org/doxygen/8.1/wmaprodec_8c_source.html); it is an independently generated silent bitstream. It contains no recording, game data or external media.

For FFmpeg 8.1.4, the packet produces exactly 3520 PCM frames before draining and 8128 total frames, after its initial sample trim. All sample elements are zero. The test verifies these counts from the real codec, including when output is delivered in smaller, odd-sized sample buffers.

## Coverage

| Check | Evidence |
| --- | --- |
| Initialization and format limits | Every supported sample rate and channel count opens a real decoder. Invalid requests reset their output handles. |
| Packet validation | Wrong packet lengths, missing frame lengths, terminator lengths and impossible packet starts fail without PCM output. |
| Decode and drain | Valid silent frames produce the expected normal and final sample counts, without changing output sentinels. An empty stream drains without synthetic output. |
| Backpressure and ownership | A blocked packet is not consumed, pending frame output remains available, reset discards pending state, simultaneous voices remain independent. |
| Runtime loading | A sibling plugin is required even if a working directory contains the DLL. Valid provider ABI, real Rust trait decode, shared voice ownership and final library unload are verified. |

This verifies valid silent frame decoding and runtime contracts. A nonzero signal fixture and end-to-end playback are still needed to quantify audio fidelity and verify frame-exact loop or seek behavior.
