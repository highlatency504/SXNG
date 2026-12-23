# XApu synthetic ABI verification

Run the Windows x64 check with a Release build of the product DLL.

```powershell
./check.ps1 -XapuDll <path-to-xapu.dll>
```

The test runs the five exported XApu entry points by loading the supplied DLL. The synthetic stereo packet is encoded at runtime using `opus-pure` 0.2.4, and the expected decoded samples come from a separate decoder instance. No audio device, game files, captures or pre-generated media are required.

| Check | Acceptance |
| --- | --- |
| Connection validation | Unsupported operations and invalid limits return errors and reset outputs. |
| Command lifecycle | Packed structures, ordered completions, per-stream depth, result events, activation and stale handles. |
| Opus decoding | Real encoded packet, clipping by frame and buffer lengths, planar and interleaved layout, reset, invalid packet, invalid buffers, no overwrite after output. |
| Rate conversion | PCM and Opus paths, input split across commands, output chunk size and planar stride, flush, reset, and a 2:1 conversion ratio. |
| Concurrency | Independent stream submissions retain per-stream order and unique cumulative counts. |

The check measures the maximum sample error between the DLL and the separate Opus decoder for the same packet and initial state. The rate converter is tested against exact synthetic linear sample sequences. This verifies CPU-side ABI and audio sample production without claiming hardware-equivalent resampling, playback or title-level audio compatibility.
