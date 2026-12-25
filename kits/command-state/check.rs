use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use sxng_command_state::*;

fn buffer(bytes: u64, memory: MemoryClass, placement: Option<Placement>) -> ResourceDesc {
    ResourceDesc {
        kind: ResourceKind::Buffer { bytes },
        memory,
        capabilities: Capabilities {
            shader_resource: true,
            unordered_access: memory == MemoryClass::Device,
            ..Default::default()
        },
        initial: match memory {
            MemoryClass::Device => State::COMMON,
            MemoryClass::Upload => State::GENERIC_READ,
            MemoryClass::Readback => State::COPY_DEST,
        },
        placement,
    }
}

fn texture(subresources: u32, simultaneous_access: bool, initial: State) -> ResourceDesc {
    ResourceDesc {
        kind: ResourceKind::Texture {
            subresources,
            simultaneous_access,
        },
        memory: MemoryClass::Device,
        capabilities: Capabilities {
            shader_resource: true,
            unordered_access: true,
            render_target: true,
            depth_stencil: false,
        },
        initial,
        placement: None,
    }
}

fn transition(
    resource: ResourceId,
    subresources: Subresources,
    before: State,
    after: State,
) -> Barrier {
    Barrier::Transition {
        resource,
        subresources,
        before,
        after,
        split: Split::None,
    }
}

fn single_list<P>(device: &mut DeviceState<P>, kind: QueueKind) -> ListId {
    let allocator = device.create_allocator(kind).unwrap();
    device.create_list(kind, allocator).unwrap()
}

fn submit<P>(
    device: &mut DeviceState<P>,
    queue: QueueId,
    list: ListId,
    retained: P,
) -> CompletionPoint {
    device.close_list(list).unwrap();
    device
        .prepare_submission(queue, &[list])
        .unwrap()
        .commit(retained)
}

#[test]
fn copy_compute_copy_order_and_bytes() {
    let mut device = DeviceState::<&'static str>::new().unwrap();
    let copy = device.create_queue(QueueKind::Copy).unwrap();
    let compute = device.create_queue(QueueKind::Compute).unwrap();
    let upload = device
        .register_resource(buffer(64, MemoryClass::Upload, None))
        .unwrap();
    let shared = device
        .register_resource(buffer(64, MemoryClass::Device, None))
        .unwrap();
    let readback = device
        .register_resource(buffer(64, MemoryClass::Readback, None))
        .unwrap();
    let initial: Vec<u8> = (0..64).collect();

    let first = single_list(&mut device, QueueKind::Copy);
    device
        .record_copy_buffer(first, shared, 0, upload, 0, 64)
        .unwrap();
    let point1 = submit(&mut device, copy, first, "upload");
    let gpu_bytes = initial.clone();
    assert_eq!(device.resource_state(shared, 0), Ok(State::COMMON));

    let shader = single_list(&mut device, QueueKind::Compute);
    device
        .record_dispatch(
            shader,
            [1, 1, 1],
            &[Access::uav(
                shared,
                Subresources::All,
                AccessMode::ReadWrite,
                UavOrdering::Required,
            )],
        )
        .unwrap();
    device
        .record_barriers(
            shader,
            &[transition(
                shared,
                Subresources::All,
                State::UNORDERED_ACCESS,
                State::COPY_SOURCE,
            )],
        )
        .unwrap();
    device.close_list(shader).unwrap();
    assert_eq!(
        device.prepare_submission(compute, &[shader]).err(),
        Some(Error::QueueHazard {
            resource: shared,
            previous: point1
        })
    );
    assert_eq!(device.resource_state(shared, 0), Ok(State::COMMON));
    let first_signal = device.signal_point(copy).unwrap();
    device.wait_for(compute, &first_signal).unwrap();
    let prepared = device.prepare_submission(compute, &[shader]).unwrap();
    let compute_bytes: Vec<_> = gpu_bytes.iter().map(|value| value * 2).collect();
    let point2 = prepared.commit("dispatch");

    let last = single_list(&mut device, QueueKind::Copy);
    device
        .record_copy_buffer(last, readback, 0, shared, 0, 64)
        .unwrap();
    device.close_list(last).unwrap();
    assert_eq!(
        device.prepare_submission(copy, &[last]).err(),
        Some(Error::QueueHazard {
            resource: shared,
            previous: point2
        })
    );
    let second_signal = device.signal_point(compute).unwrap();
    device.wait_for(copy, &second_signal).unwrap();
    let prepared = device.prepare_submission(copy, &[last]).unwrap();
    let result = compute_bytes;
    let point3 = prepared.commit("readback");
    assert_eq!(
        result,
        initial.iter().map(|value| value * 2).collect::<Vec<_>>()
    );
    assert_eq!(device.resource_state(upload, 0), Ok(State::GENERIC_READ));
    assert_eq!(device.resource_state(readback, 0), Ok(State::COPY_DEST));
    assert_eq!(point1.serial(), 1);
    assert_eq!(point3.serial(), 2);
    assert_eq!(
        device.observe_completion(copy, 2).unwrap(),
        vec!["upload", "readback"]
    );
    assert_eq!(device.pending_submissions(compute), Ok(1));
    assert_eq!(
        device.observe_completion(compute, 1).unwrap(),
        vec!["dispatch"]
    );
}

#[test]
fn wait_dependency_is_transitive_without_an_intermediate_submission() {
    let mut device = DeviceState::<()>::new().unwrap();
    let copy = device.create_queue(QueueKind::Copy).unwrap();
    let compute = device.create_queue(QueueKind::Compute).unwrap();
    let graphics = device.create_queue(QueueKind::Direct).unwrap();
    let resource = device
        .register_resource(buffer(32, MemoryClass::Device, None))
        .unwrap();
    let writer = single_list(&mut device, QueueKind::Copy);
    device
        .record_accesses(
            writer,
            Operation::Copy,
            &[Access::write(resource, Subresources::All, State::COPY_DEST)],
        )
        .unwrap();
    submit(&mut device, copy, writer, ());
    let first = device.signal_point(copy).unwrap();
    device.wait_for(compute, &first).unwrap();
    let relayed = device.signal_point(compute).unwrap();
    device.wait_for(graphics, &relayed).unwrap();
    let reader = single_list(&mut device, QueueKind::Direct);
    device
        .record_accesses(
            reader,
            Operation::Draw,
            &[Access::read(
                resource,
                Subresources::All,
                State::VERTEX_CONSTANT,
            )],
        )
        .unwrap();
    submit(&mut device, graphics, reader, ());
}

#[test]
fn barriers_are_atomic_and_texture_states_are_per_subresource() {
    let mut device = DeviceState::<()>::new().unwrap();
    let queue = device.create_queue(QueueKind::Direct).unwrap();
    let texture = device
        .register_resource(texture(4, false, State::COMMON))
        .unwrap();
    let wrong = single_list(&mut device, QueueKind::Direct);
    device
        .record_accesses(
            wrong,
            Operation::Draw,
            &[Access::write(
                texture,
                Subresources::one(1),
                State::RENDER_TARGET,
            )],
        )
        .unwrap();
    device.close_list(wrong).unwrap();
    assert!(matches!(
        device.prepare_submission(queue, &[wrong]).err(),
        Some(Error::StateMismatch { .. })
    ));
    assert_eq!(device.resource_state(texture, 1), Ok(State::COMMON));

    let good = single_list(&mut device, QueueKind::Direct);
    device
        .record_barriers(
            good,
            &[transition(
                texture,
                Subresources::one(1),
                State::COMMON,
                State::RENDER_TARGET,
            )],
        )
        .unwrap();
    device
        .record_accesses(
            good,
            Operation::Draw,
            &[Access::write(
                texture,
                Subresources::one(1),
                State::RENDER_TARGET,
            )],
        )
        .unwrap();
    device
        .record_barriers(
            good,
            &[transition(
                texture,
                Subresources::one(1),
                State::RENDER_TARGET,
                State::PIXEL_SHADER,
            )],
        )
        .unwrap();
    submit(&mut device, queue, good, ());
    assert_eq!(device.resource_state(texture, 0), Ok(State::COMMON));
    assert_eq!(device.resource_state(texture, 1), Ok(State::PIXEL_SHADER));

    let broken = single_list(&mut device, QueueKind::Direct);
    device
        .record_barriers(
            broken,
            &[
                transition(
                    texture,
                    Subresources::one(0),
                    State::COMMON,
                    State::COPY_DEST,
                ),
                transition(
                    texture,
                    Subresources::All,
                    State::COMMON,
                    State::COPY_SOURCE,
                ),
            ],
        )
        .unwrap();
    device.close_list(broken).unwrap();
    assert!(matches!(
        device.prepare_submission(queue, &[broken]).err(),
        Some(Error::StateMismatch { .. })
    ));
    assert_eq!(device.resource_state(texture, 0), Ok(State::COMMON));
    assert_eq!(device.resource_state(texture, 1), Ok(State::PIXEL_SHADER));
    assert_eq!(device.pending_submissions(queue), Ok(1));
}

#[test]
fn batch_boundaries_control_implicit_decay() {
    let mut device = DeviceState::<()>::new().unwrap();
    let queue = device.create_queue(QueueKind::Direct).unwrap();
    let buffer = device
        .register_resource(buffer(32, MemoryClass::Device, None))
        .unwrap();
    let first = single_list(&mut device, QueueKind::Direct);
    let second = single_list(&mut device, QueueKind::Direct);
    device
        .record_accesses(
            first,
            Operation::Copy,
            &[Access::write(buffer, Subresources::All, State::COPY_DEST)],
        )
        .unwrap();
    device
        .record_accesses(
            second,
            Operation::Copy,
            &[Access::read(buffer, Subresources::All, State::COPY_SOURCE)],
        )
        .unwrap();
    device.close_list(first).unwrap();
    device.close_list(second).unwrap();
    assert!(matches!(
        device.prepare_submission(queue, &[first, second]).err(),
        Some(Error::StateMismatch { .. })
    ));
    assert_eq!(device.pending_submissions(queue), Ok(0));
    device
        .prepare_submission(queue, &[first])
        .unwrap()
        .commit(());
    assert_eq!(device.resource_state(buffer, 0), Ok(State::COMMON));
    device
        .prepare_submission(queue, &[second])
        .unwrap()
        .commit(());
    assert_eq!(device.resource_state(buffer, 0), Ok(State::COMMON));

    let texture = device
        .register_resource(texture(1, false, State::COMMON))
        .unwrap();
    let read = single_list(&mut device, QueueKind::Direct);
    let update = single_list(&mut device, QueueKind::Direct);
    device
        .record_accesses(
            read,
            Operation::Draw,
            &[
                Access::read(texture, Subresources::All, State::NON_PIXEL_SHADER),
                Access::read(texture, Subresources::All, State::PIXEL_SHADER),
            ],
        )
        .unwrap();
    let combined = State::NON_PIXEL_SHADER
        .combine_reads(State::PIXEL_SHADER)
        .unwrap();
    device
        .record_barriers(
            update,
            &[transition(
                texture,
                Subresources::All,
                combined,
                State::COPY_DEST,
            )],
        )
        .unwrap();
    device.close_list(read).unwrap();
    device.close_list(update).unwrap();
    device
        .prepare_submission(queue, &[read, update])
        .unwrap()
        .commit(());
    assert_eq!(device.resource_state(texture, 0), Ok(State::COPY_DEST));
}

#[test]
fn uav_dependencies_and_global_cache_pairing() {
    let mut device = DeviceState::<()>::new().unwrap();
    let queue = device.create_queue(QueueKind::Compute).unwrap();
    let resource = device
        .register_resource(buffer(64, MemoryClass::Device, None))
        .unwrap();
    let write = Access::uav(
        resource,
        Subresources::All,
        AccessMode::Write,
        UavOrdering::Required,
    );
    let read = Access::uav(
        resource,
        Subresources::All,
        AccessMode::Read,
        UavOrdering::Required,
    );
    let invalid = single_list(&mut device, QueueKind::Compute);
    device.record_dispatch(invalid, [1; 3], &[write]).unwrap();
    device.record_dispatch(invalid, [1; 3], &[read]).unwrap();
    device.close_list(invalid).unwrap();
    assert_eq!(
        device.prepare_submission(queue, &[invalid]).err(),
        Some(Error::UavBarrierRequired {
            resource,
            subresource: 0
        })
    );

    let valid = single_list(&mut device, QueueKind::Compute);
    assert_eq!(
        device.record_cache_sync(valid),
        Err(Error::MissingCacheSync)
    );
    device
        .record_dispatch(valid, [1; 3], &[write, read])
        .unwrap();
    device.record_global_sync(valid).unwrap();
    device.record_cache_sync(valid).unwrap();
    assert_eq!(
        device.record_cache_sync(valid),
        Err(Error::MissingCacheSync)
    );
    device.record_dispatch(valid, [1; 3], &[read]).unwrap();
    device.record_dispatch(valid, [1; 3], &[read]).unwrap();
    device
        .record_barriers(valid, &[Barrier::Uav(Some(resource))])
        .unwrap();
    device.record_dispatch(valid, [1; 3], &[write]).unwrap();
    device
        .record_dispatch(
            valid,
            [1; 3],
            &[Access::uav(
                resource,
                Subresources::All,
                AccessMode::Write,
                UavOrdering::Independent,
            )],
        )
        .unwrap();
    submit(&mut device, queue, valid, ());
}

#[test]
fn split_transition_survives_batch_and_blocks_access() {
    let mut device = DeviceState::<()>::new().unwrap();
    let queue = device.create_queue(QueueKind::Compute).unwrap();
    let other = device.create_queue(QueueKind::Compute).unwrap();
    let resource = device
        .register_resource(buffer(64, MemoryClass::Device, None))
        .unwrap();
    let begin = single_list(&mut device, QueueKind::Compute);
    let barrier = |split| Barrier::Transition {
        resource,
        subresources: Subresources::All,
        before: State::COMMON,
        after: State::UNORDERED_ACCESS,
        split,
    };
    device
        .record_barriers(begin, &[barrier(Split::Begin)])
        .unwrap();
    submit(&mut device, queue, begin, ());
    assert_eq!(device.transition_pending(resource, 0), Ok(true));
    let read = single_list(&mut device, QueueKind::Compute);
    device
        .record_dispatch(
            read,
            [1; 3],
            &[Access::uav(
                resource,
                Subresources::All,
                AccessMode::Read,
                UavOrdering::Required,
            )],
        )
        .unwrap();
    device.close_list(read).unwrap();
    assert_eq!(
        device.prepare_submission(queue, &[read]).err(),
        Some(Error::SplitPending)
    );

    let end = single_list(&mut device, QueueKind::Compute);
    device.record_barriers(end, &[barrier(Split::End)]).unwrap();
    device.close_list(end).unwrap();
    let signal = device.signal_point(queue).unwrap();
    device.wait_for(other, &signal).unwrap();
    assert_eq!(
        device.prepare_submission(other, &[end]).err(),
        Some(Error::SplitMismatch)
    );
    device
        .prepare_submission(queue, &[end, read])
        .unwrap()
        .commit(());
    assert_eq!(device.transition_pending(resource, 0), Ok(false));
    assert_eq!(device.resource_state(resource, 0), Ok(State::COMMON));
}

#[test]
fn aliasing_requires_barrier_and_cross_queue_order() {
    let mut device = DeviceState::<()>::new().unwrap();
    let first_queue = device.create_queue(QueueKind::Direct).unwrap();
    let second_queue = device.create_queue(QueueKind::Direct).unwrap();
    let allocation = AllocationKey {
        identity: 1,
        generation: 1,
    };
    let placement = |offset| {
        Some(Placement {
            allocation,
            offset,
            bytes: 64,
        })
    };
    let a = device
        .register_resource(buffer(64, MemoryClass::Device, placement(0)))
        .unwrap();
    let b = device
        .register_resource(buffer(64, MemoryClass::Device, placement(32)))
        .unwrap();
    let disjoint = device
        .register_resource(buffer(64, MemoryClass::Device, placement(128)))
        .unwrap();
    let write = |resource| Access::write(resource, Subresources::All, State::COPY_DEST);
    let first = single_list(&mut device, QueueKind::Direct);
    device
        .record_accesses(first, Operation::Copy, &[write(a)])
        .unwrap();
    let point = submit(&mut device, first_queue, first, ());

    let independent = single_list(&mut device, QueueKind::Direct);
    device
        .record_accesses(independent, Operation::Copy, &[write(disjoint)])
        .unwrap();
    submit(&mut device, second_queue, independent, ());
    let missing = single_list(&mut device, QueueKind::Direct);
    device
        .record_accesses(missing, Operation::Copy, &[write(b)])
        .unwrap();
    device.close_list(missing).unwrap();
    assert_eq!(
        device.prepare_submission(second_queue, &[missing]).err(),
        Some(Error::AliasConflict {
            requested: b,
            active: a
        })
    );

    let alias = single_list(&mut device, QueueKind::Direct);
    device
        .record_barriers(
            alias,
            &[Barrier::Alias {
                before: Some(a),
                after: Some(b),
            }],
        )
        .unwrap();
    device
        .record_accesses(alias, Operation::Copy, &[write(b)])
        .unwrap();
    device.close_list(alias).unwrap();
    assert_eq!(
        device.prepare_submission(second_queue, &[alias]).err(),
        Some(Error::QueueHazard {
            resource: a,
            previous: point
        })
    );
    let signal = device.signal_point(first_queue).unwrap();
    device.wait_for(second_queue, &signal).unwrap();
    device
        .prepare_submission(second_queue, &[alias])
        .unwrap()
        .commit(());
    let first_again = single_list(&mut device, QueueKind::Direct);
    device
        .record_barriers(
            first_again,
            &[Barrier::Alias {
                before: None,
                after: Some(a),
            }],
        )
        .unwrap();
    device
        .record_accesses(first_again, Operation::Copy, &[write(a)])
        .unwrap();
    device.close_list(first_again).unwrap();
    assert!(matches!(
        device.prepare_submission(first_queue, &[first_again]).err(),
        Some(Error::QueueHazard { .. })
    ));
    let signal = device.signal_point(second_queue).unwrap();
    device.wait_for(first_queue, &signal).unwrap();
    device
        .prepare_submission(first_queue, &[first_again])
        .unwrap()
        .commit(());
}

#[test]
fn write_ownership_and_queue_class_are_explicit() {
    let mut device = DeviceState::<()>::new().unwrap();
    let first = device.create_queue(QueueKind::Direct).unwrap();
    let second = device.create_queue(QueueKind::Direct).unwrap();
    let copy = device.create_queue(QueueKind::Copy).unwrap();
    let tex = device
        .register_resource(texture(1, false, State::COMMON))
        .unwrap();
    let writer = single_list(&mut device, QueueKind::Direct);
    device
        .record_barriers(
            writer,
            &[transition(
                tex,
                Subresources::All,
                State::COMMON,
                State::RENDER_TARGET,
            )],
        )
        .unwrap();
    device
        .record_accesses(
            writer,
            Operation::Draw,
            &[Access::write(tex, Subresources::All, State::RENDER_TARGET)],
        )
        .unwrap();
    submit(&mut device, first, writer, ());
    let signal = device.signal_point(first).unwrap();
    device.wait_for(second, &signal).unwrap();
    let other_writer = single_list(&mut device, QueueKind::Direct);
    device
        .record_accesses(
            other_writer,
            Operation::Draw,
            &[Access::write(tex, Subresources::All, State::RENDER_TARGET)],
        )
        .unwrap();
    device.close_list(other_writer).unwrap();
    assert_eq!(
        device.prepare_submission(second, &[other_writer]).err(),
        Some(Error::WriteOwnership)
    );

    let change = single_list(&mut device, QueueKind::Direct);
    device
        .record_barriers(
            change,
            &[transition(
                tex,
                Subresources::All,
                State::RENDER_TARGET,
                State::COPY_SOURCE,
            )],
        )
        .unwrap();
    submit(&mut device, first, change, ());
    let signal = device.signal_point(first).unwrap();
    device.wait_for(copy, &signal).unwrap();
    let reader = single_list(&mut device, QueueKind::Copy);
    device
        .record_accesses(
            reader,
            Operation::Copy,
            &[Access::read(tex, Subresources::All, State::COPY_SOURCE)],
        )
        .unwrap();
    device.close_list(reader).unwrap();
    assert_eq!(
        device.prepare_submission(copy, &[reader]).err(),
        Some(Error::QueueClassMismatch)
    );
    let common = single_list(&mut device, QueueKind::Direct);
    device
        .record_barriers(
            common,
            &[transition(
                tex,
                Subresources::All,
                State::COPY_SOURCE,
                State::COMMON,
            )],
        )
        .unwrap();
    submit(&mut device, first, common, ());
    let signal = device.signal_point(first).unwrap();
    device.wait_for(copy, &signal).unwrap();
    device
        .prepare_submission(copy, &[reader])
        .unwrap()
        .commit(());
    assert_eq!(device.resource_state(tex, 0), Ok(State::COMMON));
}

struct DropProbe(Arc<AtomicUsize>);

impl Drop for DropProbe {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::Relaxed);
    }
}

#[test]
fn allocator_epochs_and_private_completion_keep_payloads_alive() {
    let drops = Arc::new(AtomicUsize::new(0));
    let mut device = DeviceState::<DropProbe>::new().unwrap();
    let queue = device.create_queue(QueueKind::Direct).unwrap();
    let allocator = device.create_allocator(QueueKind::Direct).unwrap();
    let backup = device.create_allocator(QueueKind::Direct).unwrap();
    let list = device.create_list(QueueKind::Direct, allocator).unwrap();
    assert_eq!(
        device.can_reset_allocator(allocator),
        Err(Error::AllocatorRecording)
    );
    device.close_list(list).unwrap();
    let prepared = device.prepare_submission(queue, &[list]).unwrap();
    assert_eq!(prepared.point().serial(), 1);
    drop(prepared);
    assert_eq!(device.pending_submissions(queue), Ok(0));
    let first = device
        .prepare_submission(queue, &[list])
        .unwrap()
        .commit(DropProbe(drops.clone()));
    assert_eq!(
        device.can_reset_allocator(allocator),
        Err(Error::AllocatorInFlight)
    );
    assert_eq!(
        device.prepare_submission(queue, &[list]).err(),
        Some(Error::ListInFlight)
    );
    device.reset_list(list, backup).unwrap();
    assert_eq!(device.list_generation(list), Ok(2));
    device.close_list(list).unwrap();
    let second = device
        .prepare_submission(queue, &[list])
        .unwrap()
        .commit(DropProbe(drops.clone()));
    assert_eq!(drops.load(Ordering::Relaxed), 0);
    assert_eq!(device.release_queue(queue), Err(Error::QueueInFlight));
    assert_eq!(
        device.observe_completion(queue, second.serial() + 1).err(),
        Some(Error::InvalidCompletion)
    );
    drop(device.observe_completion(queue, first.serial()).unwrap());
    assert_eq!(drops.load(Ordering::Relaxed), 1);
    device.reset_allocator(allocator).unwrap();
    assert_eq!(device.allocator_generation(allocator), Ok(2));
    assert_eq!(
        device.can_reset_allocator(backup),
        Err(Error::AllocatorInFlight)
    );
    drop(device.observe_completion(queue, second.serial()).unwrap());
    assert_eq!(drops.load(Ordering::Relaxed), 2);
    device.reset_allocator(backup).unwrap();
    assert_eq!(
        device.prepare_submission(queue, &[list]).err(),
        Some(Error::StaleAllocator)
    );
    assert_eq!(
        device.observe_completion(queue, first.serial()).err(),
        Some(Error::InvalidCompletion)
    );
    device.release_list(list).unwrap();
    device.release_allocator(allocator).unwrap();
    device.release_allocator(backup).unwrap();
    device.release_queue(queue).unwrap();
}

#[test]
fn a_list_split_transfers_the_recording_without_releasing_its_allocator() {
    let mut device = DeviceState::<()>::new().unwrap();
    let kind = QueueKind::Direct;
    let queue = device.create_queue(kind).unwrap();
    let allocator = device.create_allocator(kind).unwrap();
    let prefix = device.create_list(kind, allocator).unwrap();
    {
        let _uncommitted = device.prepare_list_split(prefix).unwrap();
    }
    device.record_global_sync(prefix).unwrap();
    let suffix = device.prepare_list_split(prefix).unwrap().commit();
    assert_eq!(device.allocator_generation(allocator), Ok(1));
    assert_eq!(device.can_close_list(prefix), Err(Error::InvalidListPhase));
    assert_eq!(
        device.can_reset_allocator(allocator),
        Err(Error::AllocatorRecording)
    );
    assert_eq!(
        device.create_list(kind, allocator),
        Err(Error::AllocatorRecording)
    );
    let first = device
        .prepare_submission(queue, &[prefix])
        .unwrap()
        .commit(());
    device.observe_completion(queue, first.serial()).unwrap();
    device.release_list(prefix).unwrap();
    device.record_cache_sync(suffix).unwrap();
    let last = submit(&mut device, queue, suffix, ());
    assert_eq!(
        device.can_reset_allocator(allocator),
        Err(Error::AllocatorInFlight)
    );
    device.observe_completion(queue, last.serial()).unwrap();
    device.reset_allocator(allocator).unwrap();
    assert_eq!(
        device.prepare_submission(queue, &[suffix]).err(),
        Some(Error::StaleAllocator)
    );
}

#[test]
fn invalid_operations_and_generations_are_rejected() {
    let mut device = DeviceState::<()>::new().unwrap();
    let mut foreign = DeviceState::<()>::new().unwrap();
    let queue = device.create_queue(QueueKind::Copy).unwrap();
    let copy = single_list(&mut device, QueueKind::Copy);
    let src = device
        .register_resource(buffer(64, MemoryClass::Upload, None))
        .unwrap();
    let dst = device
        .register_resource(buffer(64, MemoryClass::Readback, None))
        .unwrap();
    let outsider = foreign
        .register_resource(buffer(64, MemoryClass::Device, None))
        .unwrap();
    assert_eq!(State::from_bits(0x9), Err(Error::InvalidState));
    assert_eq!(State::from_bits(0x8000_0000), Err(Error::InvalidState));
    assert_eq!(
        device.record_copy_buffer(copy, dst, 0, outsider, 0, 16),
        Err(Error::ForeignObject)
    );
    assert_eq!(
        device.record_copy_buffer(copy, dst, u64::MAX, src, 0, 16),
        Err(Error::InvalidRange)
    );
    assert_eq!(
        device.record_copy_buffer(copy, dst, 0, src, 63, 2),
        Err(Error::InvalidRange)
    );
    assert_eq!(
        device.record_barriers(
            copy,
            &[transition(
                src,
                Subresources::All,
                State::GENERIC_READ,
                State::COPY_SOURCE
            )]
        ),
        Err(Error::InvalidState)
    );
    assert_eq!(
        device.record_dispatch(copy, [1; 3], &[]),
        Err(Error::QueueKindMismatch)
    );
    assert_eq!(
        device.record_accesses(
            copy,
            Operation::Copy,
            &[Access::read(src, Subresources::one(1), State::COPY_SOURCE)]
        ),
        Err(Error::InvalidRange)
    );
    device.record_copy_buffer(copy, dst, 0, src, 0, 8).unwrap();
    device.close_list(copy).unwrap();
    assert_eq!(
        device.prepare_submission(queue, &[copy, copy]).err(),
        Some(Error::DuplicateList)
    );
    device.retire_resource(src).unwrap();
    assert_eq!(
        device.prepare_submission(queue, &[copy]).err(),
        Some(Error::UnknownResource)
    );
    assert_eq!(device.pending_submissions(queue), Ok(0));
}

fn copy_readback(
    source: ResourceId,
    destination: ResourceId,
    source_offset: u64,
    destination_offset: u64,
) -> ReadbackCopy {
    ReadbackCopy {
        source,
        destination,
        source_offset,
        destination_offset,
        bytes: 8,
    }
}

fn shader_range(resource: ResourceId, offset: u64, bytes: u64) -> Access {
    Access::uav(
        resource,
        Subresources::All,
        AccessMode::Write,
        UavOrdering::Required,
    )
    .with_buffer_range(ByteRange::new(offset, bytes).unwrap())
}

#[test]
fn address_shadow_prelude_dispatch_and_overlapping_tail_batches() {
    let mut device = DeviceState::<&str>::new().unwrap();
    let queue = device.create_queue(QueueKind::Compute).unwrap();
    let source = device
        .register_enhanced_resource(buffer(64, MemoryClass::Device, None), Layout::Undefined)
        .unwrap();
    let upload = device
        .register_resource(buffer(8, MemoryClass::Upload, None))
        .unwrap();
    let first_download = device
        .register_resource(buffer(8, MemoryClass::Readback, None))
        .unwrap();
    let second_download = device
        .register_resource(buffer(8, MemoryClass::Readback, None))
        .unwrap();
    let prelude = single_list(&mut device, QueueKind::Compute);
    let first = single_list(&mut device, QueueKind::Compute);
    device
        .record_copy_buffer(prelude, source, 8, upload, 0, 8)
        .unwrap();
    device.close_list(prelude).unwrap();
    assert_eq!(
        device.record_dispatch_with_barriers(
            first,
            [1; 3],
            &[Barrier::EnhancedBuffer(first_download)],
            &[shader_range(source, 8, 8)]
        ),
        Err(Error::InvalidState)
    );
    device
        .record_dispatch_with_barriers(
            first,
            [1; 3],
            &[Barrier::EnhancedBuffer(source)],
            &[shader_range(source, 8, 8)],
        )
        .unwrap();
    device.close_list(first).unwrap();
    let mut prepared = device
        .prepare_with_readbacks(
            queue,
            &[prelude, first],
            &[copy_readback(source, first_download, 8, 0)],
        )
        .unwrap();
    assert_eq!(
        prepared.readback_plan()[0].barrier,
        Some(ReadbackBarrier::EnhancedBuffer {
            resource: source,
            producers: ReadbackProducers {
                shader_uav: true,
                copy_destination: false,
                other_write: false
            }
        })
    );
    prepared.require_publication().unwrap();
    let ticket = prepared.readback_tickets()[0];
    let first = prepared.commit_with_readbacks("first");
    assert_eq!(first.readbacks, vec![ticket]);

    let second = single_list(&mut device, QueueKind::Compute);
    device
        .record_dispatch_with_barriers(
            second,
            [1; 3],
            &[Barrier::EnhancedBuffer(source)],
            &[shader_range(source, 8, 8)],
        )
        .unwrap();
    device.close_list(second).unwrap();
    let mut prepared = device
        .prepare_with_readbacks(
            queue,
            &[second],
            &[copy_readback(source, second_download, 8, 0)],
        )
        .unwrap();
    prepared.require_publication().unwrap();
    let second = prepared.commit_with_readbacks("second");
    assert_eq!(
        device
            .observe_completion(queue, second.point.serial())
            .unwrap(),
        vec!["first", "second"]
    );
    assert_eq!(
        device.readback_status(first.readbacks[0]),
        Ok(ReadbackStatus::Ready)
    );
    assert_eq!(
        device.readback_status(second.readbacks[0]),
        Ok(ReadbackStatus::Ready)
    );
    let signal = device.signal_point(queue).unwrap();
    assert_eq!(
        device.signal_visibility(&signal),
        Ok(SignalVisibility::Pending)
    );
    device
        .finish_publication(first.point, PublicationOutcome::Published)
        .unwrap();
    assert_eq!(
        device.signal_visibility(&signal),
        Ok(SignalVisibility::Pending)
    );
    device
        .finish_publication(second.point, PublicationOutcome::Published)
        .unwrap();
    assert_eq!(
        device.signal_visibility(&signal),
        Ok(SignalVisibility::Ready)
    );
}

#[test]
fn same_batch_readback_plans_actual_producers_and_whole_buffer_barrier() {
    let mut device = DeviceState::<&str>::new().unwrap();
    let queue = device.create_queue(QueueKind::Compute).unwrap();
    let source = device
        .register_enhanced_resource(buffer(64, MemoryClass::Device, None), Layout::Undefined)
        .unwrap();
    let upload = device
        .register_resource(buffer(64, MemoryClass::Upload, None))
        .unwrap();
    let target = device
        .register_resource(buffer(64, MemoryClass::Readback, None))
        .unwrap();
    let list = single_list(&mut device, QueueKind::Compute);
    device
        .record_dispatch(list, [1, 1, 1], &[shader_range(source, 0, 16)])
        .unwrap();
    device
        .record_copy_buffer(list, source, 24, upload, 0, 16)
        .unwrap();
    device.close_list(list).unwrap();

    let copies = [
        copy_readback(source, target, 48, 0),
        copy_readback(source, target, 8, 8),
        copy_readback(source, target, 24, 16),
    ];
    let prepared = device
        .prepare_with_readbacks(queue, &[list], &copies)
        .unwrap();
    let plan = prepared.readback_plan();
    assert_eq!(plan[0].barrier, None);
    assert_eq!(
        plan[1].barrier,
        Some(ReadbackBarrier::EnhancedBuffer {
            resource: source,
            producers: ReadbackProducers {
                shader_uav: true,
                copy_destination: true,
                other_write: false
            },
        })
    );
    assert_eq!(plan[2].barrier, None);
    let receipt = prepared.commit_with_readbacks("stage");
    assert_eq!(receipt.readbacks.len(), 3);
    assert_eq!(
        device.readback_status(receipt.readbacks[0]),
        Ok(ReadbackStatus::Pending)
    );
    assert_eq!(
        device
            .observe_completion(queue, receipt.point.serial())
            .unwrap(),
        vec!["stage"]
    );
    assert_eq!(
        device.readback_status(receipt.readbacks[0]),
        Ok(ReadbackStatus::Ready)
    );
    assert_eq!(
        device.resource_state(source, 0),
        Err(Error::BarrierModelMismatch)
    );

    let replaced = device
        .prepare_with_readbacks(queue, &[], &[copy_readback(source, target, 40, 0)])
        .unwrap()
        .commit_with_readbacks("replacement");
    assert_eq!(
        device.readback_status(receipt.readbacks[0]),
        Ok(ReadbackStatus::Stale)
    );
    assert_eq!(
        device.readback_status(receipt.readbacks[1]),
        Ok(ReadbackStatus::Ready)
    );
    assert_eq!(
        device.readback_status(replaced.readbacks[0]),
        Ok(ReadbackStatus::Pending)
    );
    device.retire_resource(target).unwrap();
    assert_eq!(
        device.readback_status(replaced.readbacks[0]),
        Ok(ReadbackStatus::Stale)
    );
    assert_eq!(
        device
            .observe_completion(queue, replaced.point.serial())
            .unwrap(),
        vec!["replacement"]
    );
}

#[test]
fn native_completion_does_not_publish_guest_memory() {
    let mut device = DeviceState::<&str>::new().unwrap();
    let producer = device.create_queue(QueueKind::Compute).unwrap();
    let consumer = device.create_queue(QueueKind::Copy).unwrap();
    let source = device
        .register_resource(buffer(64, MemoryClass::Device, None))
        .unwrap();
    let destination = device
        .register_resource(buffer(64, MemoryClass::Readback, None))
        .unwrap();

    let mut prepared = device
        .prepare_with_readbacks(producer, &[], &[copy_readback(source, destination, 0, 0)])
        .unwrap();
    prepared.require_publication().unwrap();
    prepared.require_publication().unwrap();
    let receipt = prepared.commit_with_readbacks("staging");
    let producer_signal = device.signal_point(producer).unwrap();
    assert_eq!(
        device.signal_visibility(&producer_signal),
        Ok(SignalVisibility::Pending)
    );
    assert_eq!(
        device.signal_requires_publication(&producer_signal),
        Ok(true)
    );
    assert_eq!(
        device.finish_publication(receipt.point, PublicationOutcome::Published),
        Err(Error::InvalidCompletion)
    );

    device.wait_for(consumer, &producer_signal).unwrap();
    let list = single_list(&mut device, QueueKind::Copy);
    let consumer_point = submit(&mut device, consumer, list, "consumer");
    let consumer_signal = device.signal_point(consumer).unwrap();
    assert_eq!(consumer_signal.points().count(), 2);
    assert_eq!(
        device.signal_requires_publication(&consumer_signal),
        Ok(true)
    );
    assert_eq!(
        device
            .observe_completion(consumer, consumer_point.serial())
            .unwrap(),
        vec!["consumer"]
    );
    assert_eq!(
        device.signal_visibility(&consumer_signal),
        Ok(SignalVisibility::Pending)
    );
    assert_eq!(
        device
            .observe_completion(producer, receipt.point.serial())
            .unwrap(),
        vec!["staging"]
    );
    assert_eq!(
        device.readback_status(receipt.readbacks[0]),
        Ok(ReadbackStatus::Ready)
    );
    assert!(device.is_complete(receipt.point));
    assert_eq!(device.release_queue(producer), Err(Error::QueueInFlight));
    assert_eq!(
        device
            .prepare_with_readbacks(producer, &[], &[copy_readback(source, destination, 8, 0)])
            .err(),
        Some(Error::PublicationInFlight {
            resource: destination,
            previous: receipt.point,
        })
    );
    let disjoint = device
        .prepare_with_readbacks(producer, &[], &[copy_readback(source, destination, 8, 8)])
        .unwrap();
    drop(disjoint);
    assert_eq!(
        device.signal_visibility(&producer_signal),
        Ok(SignalVisibility::Pending)
    );
    assert_eq!(
        device.signal_visibility(&consumer_signal),
        Ok(SignalVisibility::Pending)
    );

    device
        .finish_publication(receipt.point, PublicationOutcome::Published)
        .unwrap();
    assert_eq!(
        device.signal_visibility(&producer_signal),
        Ok(SignalVisibility::Ready)
    );
    assert_eq!(
        device.signal_visibility(&consumer_signal),
        Ok(SignalVisibility::Ready)
    );
    assert_eq!(
        device.signal_requires_publication(&producer_signal),
        Ok(false)
    );
    assert_eq!(
        device.signal_requires_publication(&consumer_signal),
        Ok(false)
    );
    assert_eq!(
        device.finish_publication(receipt.point, PublicationOutcome::Published),
        Err(Error::InvalidPublication)
    );
    let reusable = device
        .prepare_with_readbacks(producer, &[], &[copy_readback(source, destination, 8, 0)])
        .unwrap();
    drop(reusable);
    device.release_queue(producer).unwrap();
    assert_eq!(
        device.signal_visibility(&producer_signal),
        Ok(SignalVisibility::Ready)
    );
}

#[test]
fn publication_failures_are_ordered_and_scoped_to_the_signal_frontier() {
    let mut device = DeviceState::<()>::new().unwrap();
    let queue = device.create_queue(QueueKind::Direct).unwrap();
    let independent = device.create_queue(QueueKind::Direct).unwrap();
    let source = device
        .register_resource(buffer(64, MemoryClass::Device, None))
        .unwrap();
    let destination = device
        .register_resource(buffer(64, MemoryClass::Readback, None))
        .unwrap();

    let mut abandoned = device
        .prepare_with_readbacks(queue, &[], &[copy_readback(source, destination, 0, 0)])
        .unwrap();
    abandoned.require_publication().unwrap();
    drop(abandoned);

    let list = single_list(&mut device, QueueKind::Direct);
    device.close_list(list).unwrap();
    let mut ordinary = device.prepare_submission(queue, &[list]).unwrap();
    assert_eq!(
        ordinary.require_publication(),
        Err(Error::InvalidPublication)
    );
    let ordinary_point = ordinary.commit(());
    let ordinary_signal = device.signal_point(queue).unwrap();
    device
        .observe_completion(queue, ordinary_point.serial())
        .unwrap();
    assert_eq!(
        device.signal_visibility(&ordinary_signal),
        Ok(SignalVisibility::Ready)
    );

    let mut first = device
        .prepare_with_readbacks(queue, &[], &[copy_readback(source, destination, 0, 0)])
        .unwrap();
    first.require_publication().unwrap();
    let first = first.commit_with_readbacks(()).point;
    let first_signal = device.signal_point(queue).unwrap();

    let mut second = device
        .prepare_with_readbacks(queue, &[], &[copy_readback(source, destination, 8, 8)])
        .unwrap();
    second.require_publication().unwrap();
    let second = second.commit_with_readbacks(()).point;
    let second_signal = device.signal_point(queue).unwrap();
    device.observe_completion(queue, second.serial()).unwrap();

    device
        .finish_publication(second, PublicationOutcome::Failed)
        .unwrap();
    assert_eq!(
        device.signal_visibility(&second_signal),
        Ok(SignalVisibility::Pending)
    );
    assert_eq!(
        device.signal_visibility(&ordinary_signal),
        Ok(SignalVisibility::Ready)
    );
    device
        .finish_publication(first, PublicationOutcome::Published)
        .unwrap();
    assert_eq!(
        device.signal_visibility(&first_signal),
        Ok(SignalVisibility::Ready)
    );
    assert_eq!(
        device.signal_visibility(&second_signal),
        Ok(SignalVisibility::PublicationFailed(second))
    );
    assert_eq!(
        device.signal_requires_publication(&ordinary_signal),
        Ok(false)
    );
    assert_eq!(device.signal_requires_publication(&first_signal), Ok(false));
    assert_eq!(device.signal_requires_publication(&second_signal), Ok(true));

    let own_signal = device.signal_point(independent).unwrap();
    assert_eq!(
        device.signal_visibility(&own_signal),
        Ok(SignalVisibility::Ready)
    );
    device.wait_for(independent, &second_signal).unwrap();
    let dependent_signal = device.signal_point(independent).unwrap();
    assert_eq!(
        device.signal_visibility(&dependent_signal),
        Ok(SignalVisibility::PublicationFailed(second))
    );
}

#[test]
fn readback_cross_queue_disjoint_and_overlap_require_distinct_dependencies() {
    let mut device = DeviceState::<()>::new().unwrap();
    let producer = device.create_queue(QueueKind::Compute).unwrap();
    let consumer = device.create_queue(QueueKind::Copy).unwrap();
    let source = device
        .register_enhanced_resource(buffer(64, MemoryClass::Device, None), Layout::Undefined)
        .unwrap();
    let target = device
        .register_resource(buffer(64, MemoryClass::Readback, None))
        .unwrap();

    let shader = single_list(&mut device, QueueKind::Compute);
    device
        .record_dispatch(shader, [1, 1, 1], &[shader_range(source, 0, 16)])
        .unwrap();
    let written = submit(&mut device, producer, shader, ());
    let signal = device.signal_point(producer).unwrap();

    let disjoint = device
        .prepare_with_readbacks(consumer, &[], &[copy_readback(source, target, 32, 0)])
        .unwrap();
    assert_eq!(disjoint.readback_plan()[0].barrier, None);
    disjoint.commit(());
    let overlap = [copy_readback(source, target, 8, 8)];
    assert!(
        matches!(device.prepare_with_readbacks(consumer, &[], &overlap), Err(Error::QueueHazard { resource, previous }) if resource == source && previous == written)
    );
    device.wait_for(consumer, &signal).unwrap();
    let prepared = device
        .prepare_with_readbacks(consumer, &[], &overlap)
        .unwrap();
    assert_eq!(prepared.readback_plan()[0].barrier, None);
    let receipt = prepared.commit_with_readbacks(());
    assert_eq!(
        device.readback_status(receipt.readbacks[0]),
        Ok(ReadbackStatus::Pending)
    );
    let later = single_list(&mut device, QueueKind::Compute);
    device
        .record_dispatch(later, [1, 1, 1], &[shader_range(source, 8, 8)])
        .unwrap();
    device.close_list(later).unwrap();
    assert!(matches!(device.prepare_submission(producer, &[later]),
        Err(Error::QueueHazard { resource, previous }) if resource == source && previous == receipt.point));
    let copied = device.signal_point(consumer).unwrap();
    device.wait_for(producer, &copied).unwrap();
    device
        .prepare_submission(producer, &[later])
        .unwrap()
        .commit(());
    device
        .observe_completion(consumer, receipt.point.serial())
        .unwrap();
    assert_eq!(
        device.readback_status(receipt.readbacks[0]),
        Ok(ReadbackStatus::Ready)
    );
}

#[test]
fn legacy_shader_readback_transitions_and_invalid_plan_is_atomic() {
    let mut device = DeviceState::<()>::new().unwrap();
    let queue = device.create_queue(QueueKind::Direct).unwrap();
    let source = device
        .register_resource(buffer(64, MemoryClass::Device, None))
        .unwrap();
    let target = device
        .register_resource(buffer(64, MemoryClass::Readback, None))
        .unwrap();
    let shader = single_list(&mut device, QueueKind::Direct);
    device
        .record_dispatch(shader, [1, 1, 1], &[shader_range(source, 0, 16)])
        .unwrap();
    device.close_list(shader).unwrap();
    let invalid = [
        copy_readback(source, target, 0, 0),
        copy_readback(source, target, 20, 4),
    ];
    assert!(matches!(
        device.prepare_with_readbacks(queue, &[shader], &invalid),
        Err(Error::InvalidRange)
    ));
    assert_eq!(device.pending_submissions(queue), Ok(0));
    assert_eq!(device.resource_state(source, 0), Ok(State::COMMON));
    let prepared = device
        .prepare_with_readbacks(queue, &[shader], &[copy_readback(source, target, 0, 0)])
        .unwrap();
    assert_eq!(
        prepared.readback_plan()[0].barrier,
        Some(ReadbackBarrier::LegacyTransition {
            resource: source,
            before: State::UNORDERED_ACCESS,
        })
    );
    prepared.commit(());
    let subsequent = device
        .prepare_with_readbacks(queue, &[], &[copy_readback(source, target, 4, 8)])
        .unwrap();
    assert_eq!(subsequent.readback_plan()[0].barrier, None);
    subsequent.commit(());
    assert_eq!(device.resource_state(source, 0), Ok(State::COMMON));
    let next_shader = single_list(&mut device, QueueKind::Direct);
    device
        .record_dispatch(next_shader, [1, 1, 1], &[shader_range(source, 0, 16)])
        .unwrap();
    submit(&mut device, queue, next_shader, ());
}

#[test]
fn enhanced_buffer_ranges_need_dependencies_only_when_intersecting() {
    let mut device = DeviceState::<()>::new().unwrap();
    let queue = device.create_queue(QueueKind::Compute).unwrap();
    let source = device
        .register_enhanced_resource(buffer(64, MemoryClass::Device, None), Layout::Undefined)
        .unwrap();
    let list = single_list(&mut device, QueueKind::Compute);
    device
        .record_dispatch(list, [1, 1, 1], &[shader_range(source, 0, 8)])
        .unwrap();
    device
        .record_dispatch(list, [1, 1, 1], &[shader_range(source, 16, 8)])
        .unwrap();
    let read = Access::read(source, Subresources::All, State::NON_PIXEL_SHADER)
        .with_buffer_range(ByteRange::new(32, 8).unwrap());
    device.record_dispatch(list, [1, 1, 1], &[read]).unwrap();
    device.close_list(list).unwrap();
    device
        .prepare_submission(queue, &[list])
        .unwrap()
        .commit(());

    let invalid = single_list(&mut device, QueueKind::Compute);
    device
        .record_dispatch(invalid, [1, 1, 1], &[shader_range(source, 0, 8)])
        .unwrap();
    let read = Access::read(source, Subresources::All, State::NON_PIXEL_SHADER)
        .with_buffer_range(ByteRange::new(4, 8).unwrap());
    device.record_dispatch(invalid, [1, 1, 1], &[read]).unwrap();
    device.close_list(invalid).unwrap();
    assert!(
        matches!(device.prepare_submission(queue, &[invalid]), Err(Error::EnhancedBarrierRequired { resource, .. }) if resource == source)
    );
}

#[test]
fn enhanced_texture_layout_persists_and_interop_requires_common() {
    let mut device = DeviceState::<()>::new().unwrap();
    let queue = device.create_queue(QueueKind::Direct).unwrap();
    let tex = device
        .register_enhanced_resource(texture(2, false, State::COMMON), Layout::UnorderedAccess)
        .unwrap();
    let first = single_list(&mut device, QueueKind::Direct);
    device
        .record_dispatch(
            first,
            [1, 1, 1],
            &[Access::uav(
                tex,
                Subresources::one(0),
                AccessMode::Write,
                UavOrdering::Required,
            )],
        )
        .unwrap();
    device
        .record_barriers(
            first,
            &[Barrier::EnhancedTexture {
                resource: tex,
                subresources: Subresources::one(0),
                before: Layout::UnorderedAccess,
                after: Layout::ShaderResource,
                discard: false,
            }],
        )
        .unwrap();
    submit(&mut device, queue, first, ());
    assert_eq!(device.resource_layout(tex, 0), Ok(Layout::ShaderResource));
    assert_eq!(device.resource_layout(tex, 1), Ok(Layout::UnorderedAccess));
    let second = single_list(&mut device, QueueKind::Direct);
    device
        .record_barriers(
            second,
            &[
                Barrier::EnhancedTexture {
                    resource: tex,
                    subresources: Subresources::one(0),
                    before: Layout::ShaderResource,
                    after: Layout::Common,
                    discard: false,
                },
                transition(tex, Subresources::one(0), State::COMMON, State::COPY_DEST),
            ],
        )
        .unwrap();
    submit(&mut device, queue, second, ());
    assert_eq!(device.resource_state(tex, 0), Ok(State::COPY_DEST));
    assert_eq!(device.resource_layout(tex, 1), Ok(Layout::UnorderedAccess));
}
