# Command state and readback dependencies

## Design decision

The command-state component provides a device-scoped, platform-independent state and dependency model for D3D12 command recording and submission. It has no graphics API handles and no third-party dependencies.

A command-list-local state cache cannot validate transitions or hazards between lists that are reordered at submission. A single global state map updated during recording also cannot represent concurrently recorded lists. The selected design records operations per list and applies them in submission order against a transactional shadow of the touched device resources. The adapter retains the native list, queue, resource and fence objects and remains responsible for creating native commands. This boundary permits deterministic testing of the dependency model independently of GPU access.

The product crate lives in `Engine/compat/command-state` and is a normal engine workspace member. Its independent validation kit lives on the lab branch. The native D3D12 adapter uses this crate for command-list, allocator and queue lifetime tracking. The crate does not submit GPU commands itself.

## Ownership and submission

| Object | Contract |
| --- | --- |
| `DeviceState<P>` | Owns registries, resource state, queue order and retained payloads. The adapter serializes mutations for each device. |
| `ResourceId`, `ListId`, `AllocatorId`, `QueueId` | Device-scoped, never-reused logical identifiers. Register after successful native creation and retire or release at the corresponding logical lifetime boundary. |
| `AllocationKey` | Identifies a specific underlying allocation and its generation. Supply real overlapping placements for placed or aliased resources. Reuse an identity only with the correct generation. |
| `CompletionPoint` | Queue and monotonically increasing private submission serial. It is independent of guest fence values. |
| `SignalPoint` | Immutable snapshot of the queue dependency frontier. Capture after the native queue signal is accepted. Apply `wait_for` only after a corresponding native queue wait is accepted. |
| `PreparedSubmission` | Validates closed lists in array order, allocator epochs, transitions, access and dependency hazards, and requested tail copies. Holds exclusive device access until committed or dropped. |
| `PreparedListSplit` | Reserves the successor identifier for an open list. Commit closes the prefix and transfers recording ownership to the successor with the same allocator epoch. |
| `P` | Native lifetime payload holding all references, including tail command lists, allocators, descriptors and staging storage required until private GPU completion. |

Register buffers, textures, heap classes, capability flags and initial states at creation. Use `register_enhanced_resource` for enhanced-mode textures with a known initial layout, and for enhanced-mode buffers with `Layout::Undefined` as the layout-free registration marker. Native heap restrictions remain authoritative. Upload and readback heaps retain their fixed legacy access constraints.

Create list and allocator identifiers in the native wrapper. Use the allocator reset, list reset and close checks before changing native state. A list generation can refer only to the allocator epoch against which it was recorded. A native failure must leave the CPU representation of the previous phase intact.

`submission::Commands` owns one synchronized registry per guest device. Direct, compute and copy lists and allocators register with it. `append_for_execution` captures each recorded generation and its native list, allocator, recorded dispatches and target descriptor heaps. The allocator's shared resource collection keeps its native upload and dispatch references alive without duplicating that collection for each submitted list. Allocator reset clears the collection only after the registry verifies that no current recording, deferred submission or in-flight batch depends on the allocator. The adapter verifies the captured list generation under the registry lock and validates each native batch before refreshing submission-time address reads. Each queue owns a private native fence. The retained batch is independent of the lifetime of the guest list and allocator wrappers. The guest remains responsible for resource references required by its command stream.

The adapter records a successor with a separate native allocator when a list reaches a memory-value wait. It commits the tracker split after closing the native prefix and restores raster state on the successor. Each guest submission validates its captured lists and captures all wait destinations before enqueuing the first batch. Queue retirement publishes the prefix before evaluating the wait. The successor remains deferred until the captured predicate passes. Staged CPU reads for that batch refresh when it is actually submitted. A stale capture fails the deferred actions and signals their pending guest fences with failure. Present operations keep their queue position while the presentation call runs outside the registry lock.

The retirement worker starts on the first submission or queue signal. It polls private fence values when signaled by a Windows event, with a timed fallback while submissions or signals remain outstanding. Queue operations serialize through the same registry. Dropping an idle device wakes and joins its worker. When a released device has outstanding work, the worker retains the native objects until GPU completion or confirmed device removal. The adapter module is pinned for the process lifetime when the worker starts, so its native callbacks and thread code remain valid during this deferred teardown.

Prepare the complete list array on the intended queue. Issue the corresponding native submission using the validated array and any planned tail commands, then signal a private, monotonically increasing completion fence. Commit the actual accepted submission with a retained payload. A failed operation before native execution can drop the preparation. If native execution is accepted and private signaling later fails, commit and retain the payload until completion is proven or controlled device teardown occurs.

Call `observe_completion(queue, serial)` only from verified host fence completion. It advances the queue's private completed serial and returns the payloads that can be retired. A guest fence can be signaled by multiple sources or reused with non-monotonic values. The native adapter must resolve those semantics to proven signal associations before applying dependency frontiers. Pending waits on a future signal require separate native scheduling and are outside this model.

## Recording and barriers

- Translate explicit guest state transitions and barriers at `record_transitions` into `record_barriers`. Retain the distinction between legacy transitions, UAV barriers, aliasing and enhanced texture or buffer barriers.
- At `record_dispatch`, provide each known SRV, UAV and indirect-argument access using the currently bound descriptors. Draw, clear and resolve commands use the same access representation. Use `ByteRange` for exact buffer intervals; unknown shader-referenced intervals cover the entire buffer. Empty dispatch dimensions record no resource access.
- At `copy_buffer_region`, use `record_copy_buffer` with both offsets and exact byte count. The model validates sizes without reading any guest or host memory.
- Translate cache pairing through `record_global_sync` and `record_cache_sync` only where the native command implements the corresponding full dependency. A partial synchronization must not be presented as a full one.
- Record enhanced texture layout transitions per subresource. A layout survives a submission boundary. Legacy state promotion and decay are applied at the complete execute batch boundary, never between lists in the same batch. Switch between legacy and enhanced models only through synchronized common state.
- A legacy UAV barrier synchronizes legacy UAV accesses. An enhanced buffer or global barrier denotes a full dependency for the represented prior accesses. The native adapter must validate and implement the actual synchronization/access masks before recording such a contract. Native scope translation and feature detection stay with the graphics adapter.

The tracker records logical ranges for buffers, enforces one ordered writer queue per resource and checks other queues for overlapping read/write hazards. Completed private fence points and proven transitive queue waits satisfy a dependency. Concurrent disjoint accesses can avoid unnecessary dependencies when the resource access model permits it. Whole-resource transitions and alias operations conservatively order all prior resource users.

## Readback tail

`DeviceState::prepare_with_readbacks(queue, lists, copies)` adds buffer readback operations after the supplied command lists. Each requested copy specifies a device buffer source, a readback heap destination, byte offsets and length. Invalid spans, overlapping destination intervals in one batch, unresolved accesses and incorrect queue or resource ownership reject the complete preparation.

Examine `PreparedSubmission::readback_plan()` before submitting. For each ordered entry:

1. Emit its optional barrier. For legacy state, use `LegacyTransition` from the indicated prior state to copy source. For `EnhancedBuffer`, use an enhanced whole-buffer access dependency.
2. Emit the requested native buffer copy. The tail contains only the planned synchronization and copy operations.
3. Submit the tail with the preceding lists in the **same native ExecuteCommandLists array** when the plan represents one batch.

For an overlapping shader write in that execute batch, the enhanced dependency includes a before scope covering all relevant shader stages and unordered access, and an after scope covering copy and copy-source access. For overlapping copy writes, cover copy and copy-destination access as preceding producers. When a whole-buffer barrier is required, the producer flags include all unflushed writes on that buffer, including disjoint writes of other classes. Translate any other write conservatively to the valid native producer scopes. The enhanced buffer barrier uses offset zero and a whole resource size. The byte interval is for logical dependency selection.

A disjoint read does not need a new range-derived barrier. The adapter must supply full intervals when its access information is incomplete.

This plan deliberately places the copies at the end of one native execute batch. D3D12 completes commands and flushes prior writes at execute-batch completion. Legacy buffer state then decays to common, and enhanced buffers have no persistent layout. Consequently the plan needs no return transition to UAV or post-copy access barrier. Before that boundary the legacy buffer is still in copy-source state (or a compatible combined read state). The plan must not be inserted ahead of other guest commands in the same execution. If intermediate copy placement is introduced, it needs a separate contract with a dependency from the copy to the next consumer and, for legacy barriers, the actual transition required by the next access.

The next same-queue native execute batch can start with a valid legacy promotion or enhanced access. A subsequent queue that writes bytes read by the copy must prove a dependency on the readback submission unless its private completion has already been observed. Disjoint enhanced read/write intervals remain eligible for independent scheduling within the queue and resource restrictions. See the barrier-free access and legacy state decay sections of the D3D12 references below.

After native acceptance, `commit_with_readbacks` returns the private completion point and generation-specific tickets. Retain the destination and its native staging allocation in the submission payload. A ticket is Pending until its private completion point is observed, Ready only while the matching destination interval holds that copy, or Stale after retirement, alias invalidation or a later write overlapping that interval.

When publishing data from staging into a separately mapped memory domain, pair each ticket with the corresponding write-range capture token obtained before native execution. The memory service owns mapping generation and validates the whole capture before publishing disjoint spans. Publish only after the staging ticket is Ready and the capture validates the original mapping. Cancel the token on an abandoned preparation, a Stale ticket, failed mapping validation or controlled teardown. Native resource lifetime extends until actual private fence completion even if publication has already been canceled.

### Address-backed shader buffers

`writeback::AddressBuffer` lazily creates a native default-heap buffer when an unordered-access-capable address resource is bound to a compute SRV or UAV. Its guest address and size remain fixed. `ShadowUse` records the view's precise byte interval and conservative access mode. The table owns the native resource and the logical registration holds a weak reference; recorded dispatches and submitted batches extend the lifetime until their last reference is released.

At submission, coalesce adjacent and overlapping descriptor intervals. Capture each writable interval through XMem, create its readback staging, and record a prelude with upload copies covering the intervals that need a CPU refresh. The prelude and guest lists participate in the same transactional dependency preparation. Each shadow dispatch records a full-buffer enhanced dependency from the relevant copy and shader scopes into its shader read or unordered access. The prepared readback plan selects the actual final producer scope for the tail barriers and copies. Prelude, guest lists and tail form one native execution batch.

The host retains bytes produced by queued GPU writes in the shadow buffer. A subsequent ordered batch reuses those bytes and uploads only the remaining intervals. The adapter validates the old capture tokens after preparing the new captures, before accepting the next execution. If a mapping was replaced during the interval, the new execution is refused. At GPU retirement, ticket validation and single-use capture publication precede CPU fence completion. Submissions that write overlapping bytes publish in acceptance order even if private completion fences are observed out of order across queues. Independent disjoint ranges may publish as soon as their own data is ready.

The initial address-backed unordered-access path requires enhanced buffer barriers and accepts typed, raw and structured compute-buffer views. Read-only address views retain the upload path on devices without enhanced barriers. The adapter validates virtual range overlaps between separately shadowed address resources and staged CPU reads. Overlapping aliases without a common native shadow are refused while the GPU data is pending; physical aliases at different virtual addresses and general address-backed copy-destination and texture write paths need their own integration.

## CPU-visible fence completion

Call `PreparedSubmission::require_publication()` before native execution when any planned readback needs deferred CPU publication. This reserves the bookkeeping before submitting work. Dropping the preparation without committing creates no outstanding publication. Each committed batch marks its private completion point as requiring publication.

`observe_completion` advances GPU completion and returns the retained payloads. An adapter keeps any required staging payload until its CPU work finishes. Overwriting an overlapping staging interval for a pending publication is rejected, even after its GPU submission completed. Disjoint intervals remain eligible for reuse under the existing resource and queue ordering rules.

After the GPU retires, validate the readback tickets and publish their captured memory spans. Finish the batch with `finish_publication(point, Published)` only when every required publication succeeded. Report `Failed` when the required publication failed or was canceled. Completion before GPU retirement and finish calls for a batch without an outstanding publication are rejected. A queue cannot be retired while it has unfinished publication work.

Native queue waits continue to use native GPU ordering. For a guest CPU fence observation or completion event, obtain the corresponding captured `SignalPoint`, observe native producer fence progress using its `points()`, and check `signal_visibility`. The guest's native fence value must also be reached. The visibility result is Pending while any relevant queue is still executing or has unfinished publication. Ready allows the adapter to expose the completed value or signal the event. PublicationFailed identifies a failed required batch once all points in the signal frontier have retired and all its publications have finished. The first failure for a queue applies to later signals that depend on that queue. Earlier and unrelated signal frontiers remain unaffected. The adapter reports this as an error instead of exposing successful CPU completion for incomplete data.

`fence::FenceValues` owns two native fences. Guest GPU waits and signals use the GPU fence. `GetCompletedValue` and completion events use the CPU fence. A queue signal captures its `SignalPoint` and enqueues a marker on a second private queue fence immediately after the guest GPU signal. The worker retires each proven marker in queue order. It signals the CPU fence only when the corresponding frontier is Ready. Publication failure signals the CPU fence with the failure sentinel and subsequent CPU observations report the error. The pending signal owns the native fences after the guest releases its queue or fence wrapper. CPU-originated signals update both fences directly. Queue signals retain their submitted values, including rewinds on an ordered queue, independent of the private marker serials.

For a queue wait involving pending publication, `signal_requires_publication` identifies a known producer frontier. If the GPU fence has not reached the requested value, an additional native wait on the producer marker establishes the tracked dependency before the consumer executes. A wait on an already observed GPU frontier can associate that completed frontier directly. Ambiguous pending signals from multiple producers are rejected when publication ordering would otherwise be uncertain. Ordinary waits, including CPU gates without a known producer submission, use native GPU fence semantics. This contract covers ordered producer timelines; competing unordered signal sources that also carry publication dependencies need additional integration and validation.

## Validation and boundaries

Run `./dev.ps1 verify -Area Engine -Profile Release -Suite CommandState` to build the product and execute the standalone lab kit. The Windows product CI runs this suite using the paired lab revision. It exercises queue ordering, copy/compute/copy state transitions, per-subresource transitions, split transitions, allocator epochs, aliasing, UAV and cache ordering, payload retention, enhanced layout persistence, same-batch shader and copy producer selection, disjoint ranges, cross-queue dependencies, stale readback tickets and the CPU publication gate. It uses synthetic CPU inputs and verifies model behavior, including deferred fence visibility, staging reuse protection, failed publication propagation and abandoned preparations.

The Graphics suite includes native hardware checks that dispatch known shader patterns, read them back on one queue and on separate queues, and explicitly publish staged bytes through the XMem capture contract, including replacement and restoration of a mapped range. The automatic cases create guest-address UAVs and compare the mapped CPU bytes after fence completion, including guard bytes, disjoint descriptor intervals, read-modify-write, stale mapping rejection, reuse of GPU bytes in successive in-flight batches and a consumer shader on another queue. The gated hardware cases attempt allocator reset and repeated submission before private GPU completion, then recycle the allocators for subsequent batches after completion. The device checks also exercise CPU fence events, a released queue with pending GPU signals, and an ordered fence rewind. No GPU throughput result is claimed by the CPU tests.

References:

- [D3D12 resource barrier guidance](https://learn.microsoft.com/en-us/windows/win32/direct3d12/using-resource-barriers-to-synchronize-resource-states-in-direct3d-12)
- [D3D12 enhanced barriers specification](https://microsoft.github.io/DirectX-Specs/d3d/D3D12EnhancedBarriers.html)
- [D3D12 queue synchronization](https://learn.microsoft.com/en-us/windows/win32/direct3d12/user-mode-heap-synchronization)
- [D3D12 command list execution and synchronization](https://learn.microsoft.com/en-us/windows/win32/direct3d12/executing-and-synchronizing-command-lists)
- [D3D12 command allocator reset](https://learn.microsoft.com/en-us/windows/desktop/api/d3d12/nf-d3d12-id3d12commandallocator-reset)

## Indirect operands

An indirect dispatch records potential shader work because its dispatch groups and optional counter are resolved by the GPU. The access plan retains the arguments and counter as indirect reads, along with any shader-visible ranges. Indexed draws add an index read. These reads use their corresponding native enhanced-barrier scopes when the resource is tracked through an XMem shadow. The queue retains the backing resources, refreshes CPU-visible ranges when needed, and preserves a preceding GPU writer's data across a fence dependency.
