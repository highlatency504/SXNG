# Grouped enhanced barrier laboratory

This kit models grouped global, buffer and texture barriers from the public [D3D12 enhanced barriers specification](https://microsoft.github.io/DirectX-Specs/d3d/D3D12EnhancedBarriers.html). It provides a CPU validator, the expected translation to legacy `ResourceBarrier` records for a host without enhanced barriers, and the desktop structure layout. It runs without a GPU and changes no product code.

## Reproduction

```powershell
python -B kits/barrier-groups/check.py
python -B kits/barrier-groups/check.py --case V20
```

The run prints one line per case and fails when any validator verdict, warning set or translation differs from the case.

## Model

`model.py` holds the enumerations with the values of the Windows SDK headers, the queue, layout, access and synchronization compatibility tables of the specification, and two classes.

`Validator(queue)` records a sequence of `Barrier` calls, each a list of groups, and legacy transitions on one command list. It reports these rules:

| Rule | Meaning |
| --- | --- |
| `type-resource` | A buffer or texture group without a resource of its own kind. |
| `sync-queue`, `access-queue`, `layout-queue` | A scope, access or layout the queue type cannot use, including queue-specific layouts on another queue and transitions into or out of the compute-accessible generic read layout outside a direct queue. |
| `access-sync` | An access bit without a compatible bit in its synchronization scope, after expanding `ALL`, `DRAW`, `ALL_SHADING` and `NON_PIXEL_SHADING`. Split sides are exempt. |
| `layout-access` | An access bit the layout does not allow on that side. Simultaneous-access textures use the extended `COMMON` set. |
| `no-access-alone`, `sync-none-access` | `NO_ACCESS` combined with other bits, or a `NONE` scope with an access other than `NO_ACCESS`. |
| `sync-none-preceded`, `sync-none-followed` | A `NONE` before scope after an earlier barrier on the subresource, or any barrier after a `NONE` after scope. |
| `sync-chain` | A later before scope that does not contain the previous after scope on the same subresource. |
| `undefined-access`, `discard-layout` | `UNDEFINED` on one side without `NO_ACCESS` there, or `DISCARD` with a defined layout before. |
| `subresource-range`, `buffer-range` | A range outside the texture, or a buffer barrier that is not offset 0 with `UINT64_MAX` or the buffer size. |
| `layout-mismatch` | A layout before that differs from the layout recorded for the subresource. |
| `split-unmatched`, `split-mismatch`, `split-interrupted`, `global-split` | Split end without a begin, an end with other layouts or accesses, another barrier inside a split, or a split global barrier. |
| `simultaneous-layout`, `rtas-access`, `rtas-common-after`, `global-access-fence-only` | A layout other than `COMMON` on a simultaneous-access texture, acceleration-structure access on another resource, `COMMON` after on an acceleration-structure buffer, and the fence-only `GLOBAL` access. |
| `legacy-not-common`, `enhanced-not-common`, `legacy-state-mismatch` | An enhanced barrier on a resource in a legacy state other than `COMMON`, a legacy transition on a texture in an enhanced layout other than a common one, or a legacy before state that differs from the tracked one. |
| `device-support` | Barrier groups recorded on a device without enhanced barriers. |

Warnings cover empty group lists and groups, `COMMON` as access before, and splits on buffers, simultaneous-access textures or common layouts left open at the end of the list.

`Translator` turns valid groups into legacy records for a host without `EnhancedBarriersSupported`. It tracks a legacy state per subresource, starting at `COMMON`.

| Enhanced barrier | Legacy records |
| --- | --- |
| Texture layout change | One transition per changed subresource, or one for all subresources when the whole texture shares a state. The layout maps to its state: queue-specific layouts as their general form, shader resource as pixel and non-pixel shader resource, generic read as the generic read state. |
| Same layout with unordered access on both sides, or `UNDEFINED` on both sides after unordered access | A UAV barrier on the resource. |
| `DISCARD` into render target, depth write or unordered access | The transition, then `DiscardResource` on the range. Other layouts need no discard because the contents are undefined. |
| Split begin and end | Transitions with the begin-only and end-only flags. |
| Buffer barrier | A transition to the union of states that the access after requires, unless the tracked state already contains it; a UAV barrier between unordered accesses. |
| Deactivation followed by activation in one call | An aliasing barrier from the deactivated to the activated resource before the activation's transition. |
| Global barrier | A null UAV barrier after unordered or acceleration-structure writes or `COMMON` access; other prior writes need the host's tracked per-resource transitions, reported as `tracked-writes`. |

## Structure layout

The desktop x64 layout is checked with `ctypes`: `D3D12_GLOBAL_BARRIER` 16 bytes, `D3D12_TEXTURE_BARRIER` 64 bytes with the resource at 24, the range at 32 and the flags at 56, `D3D12_BUFFER_BARRIER` 40 bytes with the resource at 16, offset at 24 and size at 32, and `D3D12_BARRIER_GROUP` 16 bytes with the barrier pointer at 8. Every case's groups are encoded into these structures and decoded back unchanged. Console-only layouts and entry positions need separate guest evidence.

## Cases

| Cases | Area |
| --- | --- |
| V01–V05 | Layout transitions, recorded layouts, aggregate scopes, and access against scope and layout. |
| V06–V11 | `NO_ACCESS`, `NONE` scopes and sequential scope containment. |
| V12–V15 | Subresource indices and mip, array and plane ranges, translated per subresource. |
| V16–V19 | `DISCARD` and `UNDEFINED` layouts, including the memory-only barrier. |
| V20–V25 | Split barriers: matching, unmatched, mismatched, interrupted, global and open at the end of the list. |
| V26–V32 | Global barriers, group and resource types, buffer ranges and empty groups. |
| V33–V37, V49 | Compute and copy queue restrictions. |
| V38–V43 | Simultaneous-access textures, acceleration-structure buffers, fence-only access and discouraged `COMMON` access. |
| V44–V48 | Interaction with legacy transitions and an aliasing hand-off between placed textures. |
| V50 | A device without enhanced barriers. |

## Results

Windows 11 x64, Python 3.13: the layout check passes with 53 round trips, and all 50 cases pass: 19 valid, 31 invalid and 13 with an expected translation.

## Limits

The validator covers one command list. Fence barriers, video queues, cross-list layout reconciliation at execution, and hazards between accesses that are not barriers are outside this model. The translation is the reference for a host without enhanced barriers; a host that supports them can pass validated groups through. No case has been checked against the D3D12 debug layer.
