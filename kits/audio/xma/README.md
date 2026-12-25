# XMA context and packet-ring verification

Run the context core with a bounded synthetic APU address space and a deterministic PCM decoder. This exercises the same source module used by the compatibility adapter and generates all packet/control fixtures in memory. It does not need the platform codec library or audio hardware.

From the product root, run the adjacent lab kit on Windows with the pinned Rust toolchain.

```powershell
../SXNG-Lab/kits/audio/xma/check.ps1 -SxngRoot .
```

The compiled test executable is reused under `Engine/target/xma-check` and is outside source control.

| Check | Expected result |
| --- | --- |
| Command masks | Single and batched enable/disable select only allocated contexts. Invalid indices fail before mutation. Large read advances wrap safely. |
| Original packet framing | The codec receives unmodified linked 2048-byte packets. Intervening streams are skipped; length fields and payload crossing packet and guest-buffer boundaries are validated. Contradictory continuation offsets fail before submission. |
| Input progression | Delayed PCM cannot prevent release of an already accepted compressed buffer. Dual input buffers switch in order, a refill already present before draining preserves codec state, and an incomplete frame waits for the remaining encoded payload without flushing. |
| PCM ring | Interleaved PCM uses 256-byte blocks, wraps at the configured size and respects the full flag. Initial context skip, partial final padding and input-invalid status are checked. |
| Teardown and faults | Disabled or malformed contexts release owned decoder state. Out-of-bounds memory and invalid frame lengths fail explicitly without stopping healthy contexts. |
| Packet-aligned seek and loop | Supported packet-boundary rewinds follow the linked sequence and decrement finite loop counts. Arbitrary frame-boundary loops report an unsupported operation. |

## ABI and ownership

Each context occupies 64 bytes. All words below are little-endian 32-bit values; positions within each word are given from the least significant bit.

| Word | Modeled fields |
| --- | --- |
| 0 | Input 0 packet count `[0:11]`, loop count `[12:19]`, two input-valid bits `[20:21]`, output ring size `[22:26]`, write block `[27:31]`. |
| 1 | Input 1 packet count `[0:11]`, loop-end subframe `[12:13]`, loop-start subframe skip `[17:19]`, initial skip `[24:26]`, sample rate `[27:28]`, stereo bit `[29]`, writable bit `[31]`. |
| 2 | Physical compressed bit position `[0:25]`, input error/status `[26:31]`. |
| 3 | Loop-start bit position `[0:25]`. |
| 4 | Loop-end bit position `[0:25]`, active input slot `[31]`. |
| 5, 6 | Device addresses of the two encoded input buffers, aligned down to a packet boundary. |
| 7 | Output ring device address. |
| 9 | Ring read block `[0:4]`. |

Commands 5 and 7 enable and disable one context. Commands 6 and 8 accept bit masks indexed by context number. Command 18 advances the read block and sets the writable bit when it releases blocks. The core leaves unrelated context bits intact. Word 2's six-bit input-invalid status is `0x24`.

Packet headers occupy 32 big-endian bits. They contain a six-bit frame-start count, a fifteen-bit offset before the first new frame, three metadata bits and an eight-bit inter-stream packet skip. Frame lengths occupy fifteen bits and count the frame's complete bit extent. The parser advances across linked packet boundaries without consuming headers as payload. A frame's last part may continue in another input buffer. The parser carries the outstanding payload length or partially read length field over that boundary, and decoder state remains live until a refill completes it. A missing continuation sets input-invalid status without premature codec flush; the caller can refill or disable the context.

The live context ring stores interleaved little-endian `i16` PCM. One block contains 128 sample elements, corresponding to 128 mono or 64 stereo frames. The core copies data into the ring before publishing the next write block and then marks a full ring if the write block meets the read block. The consumer must only advance released blocks; the producer does not overwrite a full ring. Any final short PCM block is padded once after draining finishes.

The core owns context state and decoder objects. It never dereferences guest addresses. Its memory adapter must provide bounded reads and writes plus masked, synchronized context-word updates. The parent must serialize core calls and ensure context allocations outlive them. Compressed packet buffers are submitted once, in linked order, with bounded output buffering and independent input-consumption accounting. A pump uses finite work and output-block budgets; a fault disables only its context.

## Limitations

Read position records packet progress through the guest buffers. The exact guest frame cursor for delayed decoder output is unverified. A packet-aligned seek requires a declared frame starting at the first payload bit, with no preceding continuation. The supported loop target ends on the last complete frame of a packet, retains all four subframes and rewinds to a packet-aligned start without a subframe skip. A decoder reset/drain is used at the boundary, so gapless loop fidelity and arbitrary bit-offset or subframe loop timing require integration evidence. Initial skip applies to the actual emitted PCM. Codec-specific overlap buffers shared between contexts are not interpreted. Other control commands and processing kinds remain outside this core.
