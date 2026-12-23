# DSP signal and lifecycle checks

This kit loads the Windows x64 `chad.dll` compatibility adapter directly. It requires Python 3 and the product's normal Rust toolchain. All samples, response partitions and expected results are generated in memory.

From the product root, build and run the kit using the adjacent lab checkout.

```powershell
cargo build --manifest-path Engine/Cargo.toml --release --locked --target x86_64-pc-windows-msvc -p sxng-chad
python -B ../SXNG-Lab/kits/audio/chad/check.py Engine/target/x86_64-pc-windows-msvc/release/chad.dll
```

Pass `--benchmark` to measure a 1024-frame block with 49 response windows after warmup. The measurement includes the DLL call and ticket/completion checks. Percentiles use milliseconds per submitted block. Report A/A variance on the same host before comparing implementations.

## Cases

| Check | Evidence |
| --- | --- |
| ABI and validation | Packed descriptor size and pointer offset, command and status layouts, bounded connection and stream inputs, malformed response lengths, initialized failure outputs. |
| Ownership | Stream limits, acquisition rollback, stale handle rejection, connection disconnect while an existing stream is live, slot reuse and double teardown. |
| Convolution | Independent sparse time-domain oracle for 512- and 1024-frame mono blocks, omitted Nyquist projection, trailing scheduling marker, multi-window overlap, partition rotation, silent tails, gain ramps and in-place processing. |
| Input sanitation | Non-finite signal samples and response coefficients, terminal-only response, invalid gain and pointer alignment. |
| Unsupported paths | Accepted stereo and other transform submissions with zeroed output and explicit `E_NOTIMPL` completion; null-output notification completes without writing samples. |
| Synchronization | Concurrent synchronous submissions produce unique ordered tickets and complete before their output is observed; deactivation and disconnection can race safely with pending callers. |

## Signal contract

Convolution uses `B` frames and `2B` transform points. Each response partition contains `2B` floats, the interleaved positive-frequency complex bins of an overlapping time-domain response window. The last partition can contain a scheduling tag beginning with word `0xfffface1`; it is excluded from processing. The Nyquist bin is omitted. For window number `p`, the corresponding time-domain samples cover `[(p-1)B, (p+1)B)` with leading zero padding.

The processor transforms a zero-padded input block and combines its spectrum with historical input spectra and the response windows. It reconstructs the negative-frequency bins and extracts the second half of the inverse transform, applying normalization `2/(2B)` and a linear per-frame gain ramp. The response is copied at activation and processing uses preallocated buffers. The oracle computes the same output through direct sparse time-domain convolution, including the omitted Nyquist contribution, without running another FFT.

The 1024-frame mono path is the primary compatibility case. The 512-frame path applies the same format and has synthetic coverage. Stereo response organization and the other block transforms remain unimplemented; completion reports their unsupported status explicitly. The exact guest scaling needs integrated audio comparison.

Handles are opaque connection or stream tokens. A successful activation returns a status pointer with submitted ticket at byte 0, completed ticket at byte 4, reserved word at byte 8 and result at byte 12. A stream serializes requests without an asynchronous worker queue. The completed ticket is published after output and result become visible, and the caller must stop polling the status before deactivating that stream. Disconnection prevents new activations; previously created streams remain valid until deactivated. All buffer addresses must refer to accessible guest memory throughout the synchronous call.
