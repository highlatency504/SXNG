# Audio adapter verification

Build the product's audio adapters with the project's pinned Windows x64 toolchain. From a product checkout with an adjacent lab checkout, run:

```powershell
./dev.ps1 verify -Area Engine -Profile Release -Suite Audio
```

| Kit | Coverage |
| --- | --- |
| `acphal` | Cached and non-cached pools, live address mapping, shape allocation rollback and ownership, bounded messages, notification bounds and concurrent submission. |
| [chad](chad/README.md) | Signal correctness against a sparse time-domain oracle, stream lifetime, invalid input and concurrent teardown. |
| [xapu](xapu/README.md) | Real Opus packets generated at runtime, PCM conversion, stream queues, events, invalid buffers and concurrent submissions. |
| [xma](xma/README.md) | Linked packet framing, context commands, bounded PCM rings, buffer refill and lifecycle against a deterministic decoder. |
| [xma-codec](xma-codec/README.md) | Optional shared XMA2 decoder, real generated valid silent packets, formats, drain/reset and loader isolation. |

Run `kits/audio/check.ps1 -DllDirectory <build-output> -Benchmark` directly to include the in-memory DSP block timing measurement. Pass `-RequireCodec` when the optional codec DLL and its dependencies are installed adjacent to `acphal.dll`; the runtime ring test must then pass. Record the exact product and lab revisions and toolchain with the result. The suite does not require game content, a physical audio endpoint or generated media in Git. These cases cover the supported CPU and ABI contracts; host playback and integrated audio fidelity still require their own verification.
