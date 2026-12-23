# Audio adapter verification

Build the product's audio adapters with the project's pinned Windows x64 toolchain. From a product checkout with an adjacent lab checkout, run:

```powershell
./dev.ps1 build -Area Engine -Profile Release
../SXNG-Lab/kits/audio/check.ps1 -DllDirectory Engine/target/x86_64-pc-windows-msvc/release
```

| Kit | Coverage |
| --- | --- |
| `acphal` | Cached and non-cached pools, live address mapping, shape allocation rollback and ownership, bounded messages, notification bounds and concurrent submission. |
| [chad](chad/README.md) | Signal correctness against a sparse time-domain oracle, stream lifetime, invalid input and concurrent teardown. |
| [xapu](xapu/README.md) | Real Opus packets generated at runtime, PCM conversion, stream queues, events, invalid buffers and concurrent submissions. |

Pass `-Benchmark` to include the in-memory DSP block timing measurement. Record the exact product and lab revisions and toolchain with the result. The suite does not require game content, a physical audio endpoint or generated media in Git. These cases cover the supported CPU and ABI contracts; host playback, XMA processing and integrated audio fidelity still require their own verification.
