# Presentation and window lifecycle

`sxng_presentation.dll`, built from `Engine/compat/presentation`, owns host windows and DXGI flip-model swap chains for a D3D12 device and direct queue supplied by its caller. It copies a guest-visible texture to the window, follows window events, resizes buffers, paces frames with fences and reports failures by phase. The D3D12.X adapter connects guest presentation calls in the graphics integration task.

## Design decision

**Context.** Presentation needs a Win32 window, a message loop, a swap chain bound to the graphics queue and a lifetime independent of any single guest object. Compatibility modules are native DLLs with explicit exports.

**Options.** Presentation could live inside the D3D12.X adapter, as a Rust library linked into it, or as its own module with a C ABI.

**Decision.** Presentation is a separate DLL with a versioned C ABI that borrows COM pointers from its caller. The adapter and the laboratory use the same entry points, and the window thread, swap chain and diagnostics are verified without guest code.

**Consequences.** Callers keep the device and queue alive and serialize destruction. ABI structures are versioned and validated at every call. The adapter adds an import of this module when it connects guest presentation.

**Validation.** The [presentation kit](https://github.com/highlatency504/SXNG/tree/lab/kits/presentation) exercises every export with synthetic devices, textures and windows.

## Exports

All functions use the `system` calling convention, return an HRESULT and never unwind. Output pointers are initialized before validation when they are nonnull and aligned. A null or misaligned required output returns `E_POINTER`.

| Export | Contract |
| --- | --- |
| `SxngWindowCreate(desc, out window, out diagnostic?)` | Creates a window on a dedicated message thread. |
| `SxngWindowHandle(window, out hwnd)` | Returns the window handle owned by the module. |
| `SxngWindowPollEvent(window, out event)` | Returns `S_OK` with the oldest event or `S_FALSE` when the queue is empty. |
| `SxngWindowDestroy(window)` | Destroys the window and joins its thread. Returns `HRESULT_FROM_WIN32(ERROR_BUSY)` while a presenter is attached. |
| `SxngPresenterCreate(window, device, queue, desc, out presenter, out diagnostic?)` | Creates a swap chain for the window on a direct queue of the device. |
| `SxngPresenterPresent(presenter, source, request, out result?)` | Presents subresource 0 of a 2D texture. |
| `SxngPresenterWaitIdle(presenter)` | Waits for submitted frames and releases retained sources. |
| `SxngPresenterDiagnostic(presenter, out diagnostic)` | Returns the most recent failure, or zeros. |
| `SxngPresenterDestroy(presenter)` | Waits for submitted frames, releases the swap chain and detaches it from the window. |

A failed destruction leaves the object valid, so the caller can retry. A successful destruction invalidates the pointer.

## Structures

All structures use C layout, natural alignment and little-endian fields. Unknown versions, flags and nonzero reserved fields return `E_INVALIDARG` with phase `Config`.

| Structure | Size | Fields |
| --- | ---: | --- |
| `WindowDesc` | 24 | `u32 version = 1`, `u32 width`, `u32 height`, `u32 flags`, `const u16* title` |
| `WindowEvent` | 24 | `u32 kind`, `u32 width`, `u32 height`, `u32 reserved`, `u64 sequence` |
| `PresenterDesc` | 36 | `u32 version = 1`, `u32 format`, `u32 buffer_count`, `u32 sync_interval`, `u32 flags`, `f32 clear[4]` |
| `PresentRequest` | 32 | `u32 version = 1`, `u32 source_state`, `u32 flags`, `u32 reserved`, `u8* capture`, `usize capture_capacity` |
| `PresentResult` | 48 | `u32 status`, `u32 width`, `u32 height`, `u32 copied_width`, `u32 copied_height`, `u32 capture_pitch`, `u64 frame`, `u64 fence`, `u32 resized`, `u32 reserved` |
| `Diagnostic` | 24 | `u32 phase`, `i32 hresult`, `i32 removed_reason`, `u32 lost`, `u64 frame` |

`WindowDesc.width` and `height` are the client size, up to 16,384; zero selects 1280×720. Flag 1 creates the window hidden. A title is null or a NUL-terminated UTF-16 string of at most 256 units.

## Windows

Each window has its own thread, which registers the window class once per module instance, creates the window and pumps its messages until destruction. The client size is tracked from `WM_SIZE`.

| Event | Kind | Meaning |
| --- | ---: | --- |
| `Resized` | 1 | The client size changed; consecutive resizes coalesce into the latest one. |
| `Minimized` | 2 | The window was minimized; the size keeps the last visible extent. |
| `Restored` | 3 | The window left the minimized state with the reported size. |
| `CloseRequested` | 4 | The user or system asked to close. The window stays open until its owner destroys it. |

The queue holds 256 events. When it is full, the oldest event is dropped. Every event has a sequence number that increases by one. Painting is validated without drawing, so only presented frames reach the client area.

## Presenter

Creation requires a direct queue that belongs to the device, two to sixteen buffers, a sync interval of zero to four and finite clear values. The swap chain uses `FLIP_DISCARD`, `STRETCH` scaling, ignored alpha and a frame-latency waitable object with a maximum latency of one fewer than the buffer count. Alt+Enter is not associated with the window.

| Format | Swap chain format | Accepted source formats |
| --- | --- | --- |
| 87 | B8G8R8A8_UNORM | B8G8R8A8 typeless, UNORM and UNORM_SRGB |
| 28 | R8G8B8A8_UNORM | R8G8B8A8 typeless, UNORM, UNORM_SRGB, UINT, SNORM and SINT |
| 24 | R10G10B10A2_UNORM | R10G10B10A2 typeless, UNORM and UINT |
| 10 | R16G16B16A16_FLOAT | R16G16B16A16 typeless, FLOAT, UNORM, UINT, SNORM and SINT |
| 0 | Follows the source | Any source above; the chain switches to the family's swap chain format |

Copies preserve bits; they do not convert color spaces or encodings.

| Flag | Meaning |
| --- | --- |
| 1 `ALLOW_TEARING` | Require tearing support. Creation fails with `DXGI_ERROR_UNSUPPORTED` when it is unavailable. |
| 2 `PREFER_TEARING` | Enable tearing when the system supports it. It cannot be combined with flag 1. |
| 4 `SIZE_FROM_SOURCE` | Size the buffers to the source. The window stretches them to its client area. |

With tearing enabled and sync interval 0, frames are presented with `DXGI_PRESENT_ALLOW_TEARING`.

### Frames

`SxngPresenterPresent` accepts a 2D, single-sample texture of the same device in any state supplied by `source_state`. COMMON and states including COPY_SOURCE are copied without a barrier; any other state is transitioned to COPY_SOURCE and back within the frame. Each frame:

1. Returns the recorded failure when the presenter is lost and checks the device removal reason.
2. Validates the source. A minimized window or a zero client area returns `S_FALSE` with status `Skipped` without GPU work.
3. Resizes the buffers when the target size or format changes. Every submitted frame completes first and the fence sequence continues.
4. Waits up to one second on the latency object and up to five seconds for the fence of the current buffer.
5. Clears the buffer, copies the intersection of source and buffer at the origin, records the optional capture and submits one command list.
6. Presents, signals the next fence value and retains the source until that buffer is reused, `WaitIdle` or destruction.

A successful result reports status 0 (`Presented`) or 2 (`Occluded`), the buffer and copied sizes, the frame count, the frame's fence and whether the buffers were resized. `Occluded` returns `S_FALSE`. Request flag 1 copies the presented buffer into `capture` as tightly packed rows of `width × bytes per pixel` after the frame completes; a shorter buffer returns `HRESULT_FROM_WIN32(ERROR_INSUFFICIENT_BUFFER)` before any GPU work.

## Diagnostics and recovery

| Phase | Value | Source of the failure |
| --- | ---: | --- |
| `Config` | 1 | Descriptors, requests, queue type or ownership, unsupported tearing |
| `Window` | 2 | Window thread, class or creation |
| `Factory` | 3 | DXGI factory |
| `SwapChain` | 4 | Swap chain, window association, latency object |
| `Buffers` | 5 | Buffer acquisition and render target views |
| `Source` | 6 | Source interface, device, dimension, samples, size or format |
| `Frame` | 7 | Latency wait, buffer fence wait, fence or event creation |
| `Record` | 8 | Allocator and command list creation, reset, recording or closing |
| `Submit` | 9 | Queue signal |
| `Present` | 10 | `IDXGISwapChain::Present` |
| `Resize` | 11 | Waiting for frames or `ResizeBuffers` |
| `Idle` | 12 | `WaitIdle` or destruction wait |
| `Device` | 13 | Device removal observed by the reason query or a fence value of `UINT64_MAX` |
| `State` | 14 | Lifecycle conflicts and inconsistent buffer indices |
| `Capture` | 15 | Capture buffer size, readback allocation or mapping |

A wait that exceeds five seconds returns `HRESULT_FROM_WIN32(WAIT_TIMEOUT)`. The diagnostic stores the HRESULT, the device removal reason when one exists and the presented frame count. `lost = 1` means that the presenter cannot continue, either because the device was removed, the HRESULT reports device loss, or the buffers could not be restored after a failed resize. Every later frame returns the same failure. Validation failures do not mark the presenter lost.

After a loss, `WaitIdle` and destruction complete without waiting for the GPU. Recovery destroys the presenter, creates a new device and queue, and creates a presenter for the same window.

## Ownership and threading

- The module calls `AddRef` on the device, queue and sources that it retains. Callers keep their references and may release a source after the present call returns.
- Window and presenter pointers come only from this module. Calls on a destroyed object are invalid. Destruction must not run concurrently with other calls on the same object.
- Presenter calls are serialized by an internal lock. Window event polling is thread-safe. The window thread never waits on a presenter.
- The capture buffer must be writable for the requested capacity during the call. Event and result outputs must be aligned writable memory.
- The swap chain is released before the window is detached, so a window always outlives the swap chains created for it.

## Validation and limitations

The presentation kit covers exact backbuffer and window pixels, clipping and letterboxing, frame and fence sequences, source retention, resize, minimize and restore, close handling, destruction order, configuration and source errors, format following, source-sized buffers, simulated device removal and recovery on a new device.

Fullscreen transitions, HDR color spaces and metadata, scaling filters, composition of multiple planes, presentation statistics and guest ABI connection are left to later graphics tasks. Read the [roadmap](ROADMAP.md).
