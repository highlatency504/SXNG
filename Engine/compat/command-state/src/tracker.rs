use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

use crate::{batch::Batch, types::*};

pub(crate) type Frontier = BTreeMap<QueueId, u64>;

pub(crate) fn include(frontier: &mut Frontier, queue: QueueId, serial: u64) {
    let value = frontier.entry(queue).or_default();
    *value = (*value).max(serial);
}

#[derive(Clone, Copy)]
pub(crate) struct SplitState {
    pub(crate) before: State,
    pub(crate) after: State,
    pub(crate) queue: QueueId,
}

#[derive(Clone, Copy)]
pub(crate) struct SubState {
    pub(crate) state: State,
    pub(crate) layout: Option<Layout>,
    pub(crate) enhanced_buffer: bool,
    pub(crate) enhanced_access: Option<(State, AccessMode)>,
    pub(crate) class: Option<QueueClass>,
    pub(crate) owner: Option<QueueId>,
    pub(crate) promoted: bool,
    pub(crate) split: Option<SplitState>,
    pub(crate) last_uav: Option<AccessMode>,
}

impl SubState {
    fn initial(state: State) -> Self {
        Self {
            state,
            layout: None,
            enhanced_buffer: false,
            enhanced_access: None,
            class: (!state.is_common()).then_some(QueueClass::Graphics),
            owner: None,
            promoted: false,
            split: None,
            last_uav: None,
        }
    }

    pub(crate) fn decay(&mut self) {
        *self = Self::initial(State::COMMON);
    }
}

#[derive(Default, Clone)]
pub(crate) struct Usage {
    pub(crate) writer: Option<CompletionPoint>,
    pub(crate) readers: Frontier,
}

impl Usage {
    pub(crate) fn points(&self) -> impl Iterator<Item = CompletionPoint> + '_ {
        self.writer.into_iter().chain(
            self.readers
                .iter()
                .map(|(&queue, &serial)| CompletionPoint { queue, serial }),
        )
    }
}

#[derive(Clone, Copy)]
pub(crate) struct BufferUse {
    pub(crate) range: ByteRange,
    pub(crate) point: CompletionPoint,
    pub(crate) mode: AccessMode,
}

#[derive(Clone)]
pub(crate) struct ResourceRecord {
    pub(crate) desc: ResourceDesc,
    pub(crate) states: Vec<SubState>,
    pub(crate) usage: Usage,
    pub(crate) buffer_uses: Vec<BufferUse>,
    pub(crate) readback_versions: Vec<ReadbackTicket>,
    pub(crate) alias_active: bool,
    pub(crate) live: bool,
}

pub(crate) enum Recorded {
    Barriers(Vec<Barrier>),
    Accesses(Vec<Access>),
    GlobalSync,
}

struct ListRecord {
    kind: QueueKind,
    allocator: AllocatorId,
    allocator_generation: u64,
    generation: u64,
    open: bool,
    cache_pending: bool,
    commands: Vec<Recorded>,
    last_execution: Option<CompletionPoint>,
}

impl ListRecord {
    fn recording(kind: QueueKind, allocator: AllocatorId, allocator_generation: u64) -> Self {
        Self {
            kind,
            allocator,
            allocator_generation,
            generation: 1,
            open: true,
            cache_pending: false,
            commands: Vec::new(),
            last_execution: None,
        }
    }
}

struct AllocatorRecord {
    kind: QueueKind,
    generation: u64,
    recording: Option<ListId>,
    usage: Frontier,
}

struct Flight<P> {
    serial: u64,
    retained: P,
}

struct QueueRecord<P> {
    kind: QueueKind,
    live: bool,
    submitted: u64,
    completed: u64,
    frontier: Frontier,
    flights: VecDeque<Flight<P>>,
    pending_publications: VecDeque<u64>,
    first_failed_publication: Option<u64>,
}

#[derive(Clone)]
pub struct SignalPoint {
    device: u64,
    frontier: Arc<Frontier>,
}

impl SignalPoint {
    pub fn points(&self) -> impl Iterator<Item = CompletionPoint> + '_ {
        self.frontier
            .iter()
            .map(|(&queue, &serial)| CompletionPoint { queue, serial })
    }
}

pub struct DeviceState<P> {
    device: u64,
    next_serial: u64,
    pub(crate) resources: BTreeMap<ResourceId, ResourceRecord>,
    pub(crate) alias_groups: BTreeMap<AllocationKey, BTreeSet<ResourceId>>,
    retired_resources: BTreeSet<ResourceId>,
    queues: BTreeMap<QueueId, QueueRecord<P>>,
    allocators: BTreeMap<AllocatorId, AllocatorRecord>,
    lists: BTreeMap<ListId, ListRecord>,
}

pub struct PreparedSubmission<'a, P> {
    device: &'a mut DeviceState<P>,
    point: CompletionPoint,
    frontier: Frontier,
    resources: BTreeMap<ResourceId, ResourceRecord>,
    lists: Vec<ListId>,
    allocators: BTreeMap<AllocatorId, Frontier>,
    readback_plan: Vec<PlannedReadback>,
    readbacks: Vec<ReadbackTicket>,
    publication_required: bool,
}

pub struct PreparedListSplit<'a, P> {
    device: &'a mut DeviceState<P>,
    prefix: ListId,
    continuation: ListId,
}

impl<P> PreparedListSplit<'_, P> {
    pub fn commit(self) -> ListId {
        let prefix = self.device.lists.get_mut(&self.prefix).unwrap();
        let allocator = prefix.allocator;
        let mut next = ListRecord::recording(prefix.kind, allocator, prefix.allocator_generation);
        next.cache_pending = std::mem::take(&mut prefix.cache_pending);
        prefix.open = false;
        self.device.lists.insert(self.continuation, next);
        self.device
            .allocators
            .get_mut(&allocator)
            .unwrap()
            .recording = Some(self.continuation);
        self.continuation
    }
}

impl<P> DeviceState<P> {
    pub fn new() -> Result<Self, Error> {
        static NEXT_DEVICE: AtomicU64 = AtomicU64::new(1);
        let device = NEXT_DEVICE
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |value| {
                value.checked_add(1)
            })
            .map_err(|_| Error::Overflow)?;
        Ok(Self {
            device,
            next_serial: 1,
            resources: BTreeMap::new(),
            alias_groups: BTreeMap::new(),
            retired_resources: BTreeSet::new(),
            queues: BTreeMap::new(),
            allocators: BTreeMap::new(),
            lists: BTreeMap::new(),
        })
    }

    fn serial(&mut self) -> Result<u64, Error> {
        let serial = self.next_serial;
        self.next_serial = serial.checked_add(1).ok_or(Error::Overflow)?;
        Ok(serial)
    }

    pub(crate) fn check_device(&self, device: u64) -> Result<(), Error> {
        if self.device == device {
            Ok(())
        } else {
            Err(Error::ForeignObject)
        }
    }

    pub fn register_resource(&mut self, desc: ResourceDesc) -> Result<ResourceId, Error> {
        if !desc.valid() {
            return Err(Error::InvalidDescriptor);
        }
        let count = desc.kind.subresources() as usize;
        let mut states = Vec::new();
        states
            .try_reserve_exact(count)
            .map_err(|_| Error::AllocationFailed)?;
        states.resize(count, SubState::initial(desc.initial));
        let resource = ResourceId {
            device: self.device,
            serial: self.serial()?,
        };
        self.resources.insert(
            resource,
            ResourceRecord {
                desc,
                states,
                usage: Usage::default(),
                buffer_uses: Vec::new(),
                readback_versions: Vec::new(),
                alias_active: false,
                live: true,
            },
        );
        if let Some(placement) = desc.placement {
            self.alias_groups
                .entry(placement.allocation)
                .or_default()
                .insert(resource);
        }
        Ok(resource)
    }

    pub fn register_enhanced_resource(
        &mut self,
        desc: ResourceDesc,
        initial: Layout,
    ) -> Result<ResourceId, Error> {
        if desc.memory != MemoryClass::Device || desc.initial != State::COMMON {
            return Err(Error::InvalidDescriptor);
        }
        let is_buffer = matches!(desc.kind, ResourceKind::Buffer { .. });
        if (is_buffer && initial != Layout::Undefined) || (!is_buffer && !initial.valid_for(desc)) {
            return Err(Error::InvalidDescriptor);
        }
        let id = self.register_resource(desc)?;
        for state in &mut self.resources.get_mut(&id).unwrap().states {
            state.enhanced_buffer = is_buffer;
            state.layout = (!is_buffer).then_some(initial);
        }
        Ok(id)
    }

    pub(crate) fn resource(&self, id: ResourceId) -> Result<&ResourceRecord, Error> {
        self.check_device(id.device)?;
        let resource = self.resources.get(&id).ok_or(Error::UnknownResource)?;
        if !resource.live {
            return Err(Error::RetiredResource);
        }
        Ok(resource)
    }

    pub fn resource_state(&self, resource: ResourceId, subresource: u32) -> Result<State, Error> {
        let state = self
            .resource(resource)?
            .states
            .get(subresource as usize)
            .ok_or(Error::InvalidRange)?;
        if state.layout.is_some() || state.enhanced_buffer {
            return Err(Error::BarrierModelMismatch);
        }
        Ok(state.state)
    }

    pub fn resource_layout(&self, resource: ResourceId, subresource: u32) -> Result<Layout, Error> {
        self.resource(resource)?
            .states
            .get(subresource as usize)
            .ok_or(Error::InvalidRange)?
            .layout
            .ok_or(Error::BarrierModelMismatch)
    }

    pub fn transition_pending(
        &self,
        resource: ResourceId,
        subresource: u32,
    ) -> Result<bool, Error> {
        self.resource(resource)?
            .states
            .get(subresource as usize)
            .map(|state| state.split.is_some())
            .ok_or(Error::InvalidRange)
    }

    pub fn retire_resource(&mut self, id: ResourceId) -> Result<(), Error> {
        self.check_device(id.device)?;
        let resource = self.resources.get_mut(&id).ok_or(Error::UnknownResource)?;
        if !resource.live {
            return Err(Error::RetiredResource);
        }
        resource.live = false;
        self.retired_resources.insert(id);
        self.collect_retired();
        Ok(())
    }

    fn collect_retired(&mut self) {
        let ready: Vec<_> = self
            .retired_resources
            .iter()
            .copied()
            .filter(|id| {
                self.resources[id]
                    .usage
                    .points()
                    .all(|point| self.is_complete(point))
            })
            .collect();
        for id in ready {
            self.retired_resources.remove(&id);
            if let Some(placement) = self
                .resources
                .remove(&id)
                .and_then(|resource| resource.desc.placement)
            {
                let group = self.alias_groups.get_mut(&placement.allocation).unwrap();
                group.remove(&id);
                if group.is_empty() {
                    self.alias_groups.remove(&placement.allocation);
                }
            }
        }
    }

    pub fn create_queue(&mut self, kind: QueueKind) -> Result<QueueId, Error> {
        let id = QueueId {
            device: self.device,
            serial: self.serial()?,
        };
        self.queues.insert(
            id,
            QueueRecord {
                kind,
                live: true,
                submitted: 0,
                completed: 0,
                frontier: Frontier::new(),
                flights: VecDeque::new(),
                pending_publications: VecDeque::new(),
                first_failed_publication: None,
            },
        );
        Ok(id)
    }

    fn queue(&self, id: QueueId) -> Result<&QueueRecord<P>, Error> {
        self.check_device(id.device)?;
        self.queues
            .get(&id)
            .filter(|queue| queue.live)
            .ok_or(Error::UnknownQueue)
    }

    pub fn release_queue(&mut self, id: QueueId) -> Result<(), Error> {
        let queue = self.queue(id)?;
        if !queue.flights.is_empty() || !queue.pending_publications.is_empty() {
            return Err(Error::QueueInFlight);
        }
        self.queues.get_mut(&id).unwrap().live = false;
        Ok(())
    }

    pub fn create_allocator(&mut self, kind: QueueKind) -> Result<AllocatorId, Error> {
        let id = AllocatorId {
            device: self.device,
            serial: self.serial()?,
        };
        self.allocators.insert(
            id,
            AllocatorRecord {
                kind,
                generation: 1,
                recording: None,
                usage: Frontier::new(),
            },
        );
        Ok(id)
    }

    fn allocator(&self, id: AllocatorId) -> Result<&AllocatorRecord, Error> {
        self.check_device(id.device)?;
        self.allocators.get(&id).ok_or(Error::UnknownAllocator)
    }

    pub fn can_reset_allocator(&self, id: AllocatorId) -> Result<(), Error> {
        let allocator = self.allocator(id)?;
        if allocator.recording.is_some() {
            return Err(Error::AllocatorRecording);
        }
        if allocator
            .usage
            .iter()
            .any(|(&queue, &serial)| !self.is_complete(CompletionPoint { queue, serial }))
        {
            return Err(Error::AllocatorInFlight);
        }
        allocator.generation.checked_add(1).ok_or(Error::Overflow)?;
        Ok(())
    }

    pub fn reset_allocator(&mut self, id: AllocatorId) -> Result<(), Error> {
        self.can_reset_allocator(id)?;
        let allocator = self.allocators.get_mut(&id).unwrap();
        allocator.generation += 1;
        allocator.usage.clear();
        Ok(())
    }

    pub fn allocator_generation(&self, id: AllocatorId) -> Result<u64, Error> {
        Ok(self.allocator(id)?.generation)
    }

    pub fn release_allocator(&mut self, id: AllocatorId) -> Result<(), Error> {
        self.can_reset_allocator(id)?;
        if self.lists.values().any(|list| list.allocator == id) {
            return Err(Error::AllocatorReferenced);
        }
        self.allocators.remove(&id);
        Ok(())
    }

    pub fn create_list(
        &mut self,
        kind: QueueKind,
        allocator_id: AllocatorId,
    ) -> Result<ListId, Error> {
        let allocator = self.allocator(allocator_id)?;
        if allocator.kind != kind {
            return Err(Error::QueueKindMismatch);
        }
        if allocator.recording.is_some() {
            return Err(Error::AllocatorRecording);
        }
        let allocator_generation = allocator.generation;
        let id = ListId {
            device: self.device,
            serial: self.serial()?,
        };
        self.lists.insert(
            id,
            ListRecord::recording(kind, allocator_id, allocator_generation),
        );
        self.allocators.get_mut(&allocator_id).unwrap().recording = Some(id);
        Ok(id)
    }

    fn list(&self, id: ListId) -> Result<&ListRecord, Error> {
        self.check_device(id.device)?;
        self.lists.get(&id).ok_or(Error::UnknownList)
    }

    fn open_list(&self, id: ListId) -> Result<&ListRecord, Error> {
        let list = self.list(id)?;
        if !list.open {
            return Err(Error::InvalidListPhase);
        }
        let allocator = self.allocator(list.allocator)?;
        if allocator.generation != list.allocator_generation || allocator.recording != Some(id) {
            return Err(Error::StaleAllocator);
        }
        Ok(list)
    }

    pub fn list_generation(&self, id: ListId) -> Result<u64, Error> {
        Ok(self.list(id)?.generation)
    }

    pub fn can_close_list(&self, id: ListId) -> Result<(), Error> {
        self.open_list(id).map(|_| ())
    }

    pub fn close_list(&mut self, id: ListId) -> Result<(), Error> {
        let allocator = self.open_list(id)?.allocator;
        self.lists.get_mut(&id).unwrap().open = false;
        self.allocators.get_mut(&allocator).unwrap().recording = None;
        Ok(())
    }

    pub fn prepare_list_split(
        &mut self,
        prefix: ListId,
    ) -> Result<PreparedListSplit<'_, P>, Error> {
        self.open_list(prefix)?;
        let continuation = ListId {
            device: self.device,
            serial: self.serial()?,
        };
        Ok(PreparedListSplit {
            device: self,
            prefix,
            continuation,
        })
    }

    pub fn can_reset_list(&self, id: ListId, allocator: AllocatorId) -> Result<(), Error> {
        let list = self.list(id)?;
        if list.open {
            return Err(Error::InvalidListPhase);
        }
        let allocator = self.allocator(allocator)?;
        if allocator.kind != list.kind {
            return Err(Error::QueueKindMismatch);
        }
        if allocator.recording.is_some() {
            return Err(Error::AllocatorRecording);
        }
        list.generation.checked_add(1).ok_or(Error::Overflow)?;
        Ok(())
    }

    pub fn reset_list(&mut self, id: ListId, allocator_id: AllocatorId) -> Result<(), Error> {
        self.can_reset_list(id, allocator_id)?;
        let allocator = self.allocators.get_mut(&allocator_id).unwrap();
        allocator.recording = Some(id);
        let list = self.lists.get_mut(&id).unwrap();
        list.allocator = allocator_id;
        list.allocator_generation = allocator.generation;
        list.generation += 1;
        list.open = true;
        list.commands.clear();
        list.cache_pending = false;
        list.last_execution = None;
        Ok(())
    }

    pub fn release_list(&mut self, id: ListId) -> Result<(), Error> {
        let list = self.list(id)?;
        let (open, allocator_id) = (list.open, list.allocator);
        if open {
            let allocator = self
                .allocators
                .get_mut(&allocator_id)
                .ok_or(Error::UnknownAllocator)?;
            if allocator.recording == Some(id) {
                allocator.recording = None;
            }
        }
        self.lists.remove(&id);
        Ok(())
    }

    fn validate_accesses(
        &self,
        kind: QueueKind,
        operation: Operation,
        accesses: &[Access],
    ) -> Result<(), Error> {
        if !operation.allows_queue(kind) {
            return Err(Error::QueueKindMismatch);
        }
        for access in accesses {
            let resource = self.resource(access.resource)?;
            ByteRange::for_resource(resource.desc, access.buffer_range)?;
            access
                .subresources
                .expand(resource.desc.kind.subresources())?;
            if !access.valid()
                || !resource.desc.allows(access.state)
                || !operation.allows_state(access.state)
            {
                return Err(Error::InvalidAccess);
            }
            if !kind.allows(access.state) {
                return Err(Error::QueueKindMismatch);
            }
        }
        Ok(())
    }

    fn append(
        &mut self,
        list: ListId,
        command: Recorded,
        cache_pending: bool,
    ) -> Result<(), Error> {
        let record = self.lists.get_mut(&list).unwrap();
        record
            .commands
            .try_reserve(1)
            .map_err(|_| Error::AllocationFailed)?;
        record.commands.push(command);
        record.cache_pending = cache_pending;
        Ok(())
    }

    pub fn record_accesses(
        &mut self,
        list: ListId,
        operation: Operation,
        accesses: &[Access],
    ) -> Result<(), Error> {
        let kind = self.open_list(list)?.kind;
        self.validate_accesses(kind, operation, accesses)?;
        let mut copy = Vec::new();
        copy.try_reserve_exact(accesses.len())
            .map_err(|_| Error::AllocationFailed)?;
        copy.extend_from_slice(accesses);
        self.append(list, Recorded::Accesses(copy), false)
    }

    pub fn record_dispatch(
        &mut self,
        list: ListId,
        groups: [u32; 3],
        accesses: &[Access],
    ) -> Result<(), Error> {
        self.record_dispatch_with_barriers(list, groups, &[], accesses)
    }

    pub fn record_dispatch_with_barriers(
        &mut self,
        list: ListId,
        groups: [u32; 3],
        barriers: &[Barrier],
        accesses: &[Access],
    ) -> Result<(), Error> {
        if groups.iter().any(|&count| count > 65535) {
            return Err(Error::InvalidRange);
        }
        self.record_shader_work(
            list,
            Operation::Dispatch,
            !groups.contains(&0),
            barriers,
            accesses,
        )
    }

    pub fn record_indirect_dispatch_with_barriers(
        &mut self,
        list: ListId,
        barriers: &[Barrier],
        accesses: &[Access],
    ) -> Result<(), Error> {
        self.record_shader_work(list, Operation::Dispatch, true, barriers, accesses)
    }

    pub fn record_draw_with_barriers(
        &mut self,
        list: ListId,
        barriers: &[Barrier],
        accesses: &[Access],
    ) -> Result<(), Error> {
        self.record_shader_work(list, Operation::Draw, true, barriers, accesses)
    }

    fn record_shader_work(
        &mut self,
        list: ListId,
        operation: Operation,
        active: bool,
        barriers: &[Barrier],
        accesses: &[Access],
    ) -> Result<(), Error> {
        let kind = self.open_list(list)?.kind;
        self.validate_accesses(kind, operation, accesses)?;
        if !active {
            self.lists.get_mut(&list).unwrap().cache_pending = false;
            return Ok(());
        }
        self.validate_barriers(kind, barriers)?;
        let mut copied_barriers = Vec::new();
        copied_barriers
            .try_reserve_exact(barriers.len())
            .map_err(|_| Error::AllocationFailed)?;
        copied_barriers.extend_from_slice(barriers);
        let mut copied_accesses = Vec::new();
        copied_accesses
            .try_reserve_exact(accesses.len())
            .map_err(|_| Error::AllocationFailed)?;
        copied_accesses.extend_from_slice(accesses);
        let record = self.lists.get_mut(&list).unwrap();
        record
            .commands
            .try_reserve(1 + usize::from(!barriers.is_empty()))
            .map_err(|_| Error::AllocationFailed)?;
        if !barriers.is_empty() {
            record.commands.push(Recorded::Barriers(copied_barriers));
        }
        record.commands.push(Recorded::Accesses(copied_accesses));
        record.cache_pending = false;
        Ok(())
    }

    pub fn record_copy_buffer(
        &mut self,
        list: ListId,
        destination: ResourceId,
        destination_offset: u64,
        source: ResourceId,
        source_offset: u64,
        bytes: u64,
    ) -> Result<(), Error> {
        self.open_list(list)?;
        for (resource, offset) in [(source, source_offset), (destination, destination_offset)] {
            let ResourceKind::Buffer { bytes: size } = self.resource(resource)?.desc.kind else {
                return Err(Error::InvalidAccess);
            };
            if offset.checked_add(bytes).is_none_or(|end| end > size) {
                return Err(Error::InvalidRange);
            }
        }
        if bytes == 0 {
            return Ok(());
        }
        if source == destination {
            return Err(Error::InvalidAccess);
        }
        self.record_accesses(
            list,
            Operation::Copy,
            &[
                Access::read(source, Subresources::All, State::COPY_SOURCE)
                    .with_buffer_range(ByteRange::new(source_offset, bytes)?),
                Access::write(destination, Subresources::All, State::COPY_DEST)
                    .with_buffer_range(ByteRange::new(destination_offset, bytes)?),
            ],
        )
    }

    fn validate_barriers(&self, kind: QueueKind, barriers: &[Barrier]) -> Result<(), Error> {
        for barrier in barriers {
            match *barrier {
                Barrier::Transition {
                    resource,
                    subresources,
                    before,
                    after,
                    ..
                } => {
                    let desc = self.resource(resource)?.desc;
                    subresources.expand(desc.kind.subresources())?;
                    if desc.memory != MemoryClass::Device
                        || before == after
                        || !desc.allows(before)
                        || !desc.allows(after)
                    {
                        return Err(Error::InvalidState);
                    }
                    if !kind.allows(before) || !kind.allows(after) {
                        return Err(Error::QueueKindMismatch);
                    }
                }
                Barrier::Uav(resource) => {
                    if kind == QueueKind::Copy {
                        return Err(Error::QueueKindMismatch);
                    }
                    if let Some(id) = resource
                        && !self.resource(id)?.desc.capabilities.unordered_access
                    {
                        return Err(Error::InvalidState);
                    }
                }
                Barrier::Alias { before, after } => {
                    let placement = |resource| -> Result<Placement, Error> {
                        self.resource(resource)?
                            .desc
                            .placement
                            .ok_or(Error::InvalidAlias)
                    };
                    match (before, after) {
                        (Some(a), Some(b)) if a == b || !placement(a)?.overlaps(placement(b)?) => {
                            return Err(Error::InvalidAlias);
                        }
                        (Some(a), None) => {
                            placement(a)?;
                        }
                        (None, Some(b)) => {
                            placement(b)?;
                        }
                        _ => {}
                    }
                }
                Barrier::EnhancedTexture {
                    resource,
                    subresources,
                    before,
                    after,
                    discard,
                } => {
                    let desc = self.resource(resource)?.desc;
                    subresources.expand(desc.kind.subresources())?;
                    if !before.valid_for(desc)
                        || !after.valid_for(desc)
                        || (discard && (before != Layout::Undefined || after == Layout::Undefined))
                        || (before == Layout::Undefined && after == Layout::Undefined)
                    {
                        return Err(Error::InvalidState);
                    }
                    if !before.allows_queue(kind) || !after.allows_queue(kind) {
                        return Err(Error::QueueKindMismatch);
                    }
                }
                Barrier::EnhancedBuffer(resource) => {
                    let desc = self.resource(resource)?.desc;
                    if !matches!(desc.kind, ResourceKind::Buffer { .. })
                        || desc.memory != MemoryClass::Device
                    {
                        return Err(Error::InvalidState);
                    }
                }
                Barrier::EnhancedGlobal => {}
            }
        }
        Ok(())
    }

    pub fn record_barriers(&mut self, list: ListId, barriers: &[Barrier]) -> Result<(), Error> {
        let kind = self.open_list(list)?.kind;
        self.validate_barriers(kind, barriers)?;
        if barriers.is_empty() {
            return Ok(());
        }
        let mut copy = Vec::new();
        copy.try_reserve_exact(barriers.len())
            .map_err(|_| Error::AllocationFailed)?;
        copy.extend_from_slice(barriers);
        self.append(list, Recorded::Barriers(copy), false)
    }

    pub fn record_global_sync(&mut self, list: ListId) -> Result<(), Error> {
        if self.open_list(list)?.kind == QueueKind::Copy {
            return Err(Error::QueueKindMismatch);
        }
        self.append(list, Recorded::GlobalSync, true)
    }

    pub fn record_cache_sync(&mut self, list: ListId) -> Result<(), Error> {
        if !self.open_list(list)?.cache_pending {
            return Err(Error::MissingCacheSync);
        }
        self.lists.get_mut(&list).unwrap().cache_pending = false;
        Ok(())
    }

    pub fn signal_point(&self, queue: QueueId) -> Result<SignalPoint, Error> {
        let frontier = self.queue(queue)?.frontier.clone();
        Ok(SignalPoint {
            device: self.device,
            frontier: Arc::new(frontier),
        })
    }

    pub fn wait_for(&mut self, queue: QueueId, signal: &SignalPoint) -> Result<(), Error> {
        self.check_device(signal.device)?;
        self.queue(queue)?;
        let target = &mut self.queues.get_mut(&queue).unwrap().frontier;
        for (&source, &serial) in signal.frontier.iter() {
            include(target, source, serial);
        }
        Ok(())
    }

    pub fn signal_visibility(&self, signal: &SignalPoint) -> Result<SignalVisibility, Error> {
        self.check_device(signal.device)?;
        let mut failure = None;
        for point in signal.points() {
            let queue = self.queues.get(&point.queue).ok_or(Error::UnknownQueue)?;
            if queue.completed < point.serial
                || queue
                    .pending_publications
                    .front()
                    .is_some_and(|&serial| serial <= point.serial)
            {
                return Ok(SignalVisibility::Pending);
            }
            if let Some(serial) = queue
                .first_failed_publication
                .filter(|&serial| serial <= point.serial)
            {
                failure.get_or_insert(CompletionPoint {
                    queue: point.queue,
                    serial,
                });
            }
        }
        Ok(failure.map_or(SignalVisibility::Ready, SignalVisibility::PublicationFailed))
    }

    pub fn signal_requires_publication(&self, signal: &SignalPoint) -> Result<bool, Error> {
        self.check_device(signal.device)?;
        for point in signal.points() {
            let queue = self.queues.get(&point.queue).ok_or(Error::UnknownQueue)?;
            if queue
                .pending_publications
                .front()
                .is_some_and(|&serial| serial <= point.serial)
                || queue
                    .first_failed_publication
                    .is_some_and(|serial| serial <= point.serial)
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub fn is_complete(&self, point: CompletionPoint) -> bool {
        self.queues
            .get(&point.queue)
            .is_some_and(|queue| queue.completed >= point.serial)
    }

    pub(crate) fn publication_pending(&self, point: CompletionPoint) -> bool {
        self.queues
            .get(&point.queue)
            .is_some_and(|queue| queue.pending_publications.contains(&point.serial))
    }

    pub(crate) fn ordered(
        &self,
        point: CompletionPoint,
        queue: QueueId,
        frontier: &Frontier,
    ) -> bool {
        point.queue == queue
            || self.is_complete(point)
            || frontier
                .get(&point.queue)
                .is_some_and(|&serial| serial >= point.serial)
    }

    pub(crate) fn queue_class(&self, queue: QueueId) -> Option<QueueClass> {
        self.queues.get(&queue).map(|record| record.kind.class())
    }

    pub fn prepare_submission(
        &mut self,
        queue: QueueId,
        lists: &[ListId],
    ) -> Result<PreparedSubmission<'_, P>, Error> {
        self.prepare_with_readbacks(queue, lists, &[])
    }

    pub fn prepare_with_readbacks(
        &mut self,
        queue: QueueId,
        lists: &[ListId],
        copies: &[ReadbackCopy],
    ) -> Result<PreparedSubmission<'_, P>, Error> {
        if lists.is_empty() && copies.is_empty() {
            return Err(Error::EmptySubmission);
        }
        let record = self.queue(queue)?;
        let kind = record.kind;
        let point = CompletionPoint {
            queue,
            serial: record.submitted.checked_add(1).ok_or(Error::Overflow)?,
        };
        let mut frontier = record.frontier.clone();
        include(&mut frontier, queue, point.serial);
        let mut seen = BTreeSet::new();
        let mut allocator_updates = BTreeMap::new();
        let mut batch = Batch::new(self, kind, point, &frontier);
        for &id in lists {
            if !seen.insert(id) {
                return Err(Error::DuplicateList);
            }
            let list = self.list(id)?;
            if list.open {
                return Err(Error::InvalidListPhase);
            }
            if list.kind != kind {
                return Err(Error::QueueKindMismatch);
            }
            let allocator = self.allocator(list.allocator)?;
            if allocator.generation != list.allocator_generation {
                return Err(Error::StaleAllocator);
            }
            if list
                .last_execution
                .is_some_and(|previous| !self.is_complete(previous))
            {
                return Err(Error::ListInFlight);
            }
            let usage = allocator_updates
                .entry(list.allocator)
                .or_insert_with(|| allocator.usage.clone());
            include(usage, queue, point.serial);
            for command in &list.commands {
                batch.apply(command)?;
            }
        }
        let mut readback_plan = Vec::new();
        let mut readbacks: Vec<ReadbackTicket> = Vec::new();
        for &copy in copies {
            let range = ByteRange::new(copy.destination_offset, copy.bytes)?;
            if readbacks.iter().any(|ticket| {
                ticket.destination == copy.destination && ticket.range.overlaps(range)
            }) {
                return Err(Error::InvalidRange);
            }
            readback_plan.push(batch.plan_readback(copy)?);
            readbacks.push(ReadbackTicket {
                destination: copy.destination,
                range,
                point,
            });
        }
        let resources = batch.finish();
        let mut recorded_lists = Vec::new();
        recorded_lists
            .try_reserve_exact(lists.len())
            .map_err(|_| Error::AllocationFailed)?;
        recorded_lists.extend_from_slice(lists);
        self.queues
            .get_mut(&queue)
            .unwrap()
            .flights
            .try_reserve(1)
            .map_err(|_| Error::AllocationFailed)?;
        Ok(PreparedSubmission {
            device: self,
            point,
            frontier,
            resources,
            lists: recorded_lists,
            allocators: allocator_updates,
            readback_plan,
            readbacks,
            publication_required: false,
        })
    }

    pub fn observe_completion(&mut self, queue: QueueId, serial: u64) -> Result<Vec<P>, Error> {
        let state = self.queue(queue)?;
        if serial < state.completed || serial > state.submitted {
            return Err(Error::InvalidCompletion);
        }
        let count = state
            .flights
            .iter()
            .take_while(|flight| flight.serial <= serial)
            .count();
        let mut retired = Vec::new();
        retired
            .try_reserve_exact(count)
            .map_err(|_| Error::AllocationFailed)?;
        let state = self.queues.get_mut(&queue).unwrap();
        state.completed = serial;
        for _ in 0..count {
            retired.push(state.flights.pop_front().unwrap().retained);
        }
        self.collect_retired();
        Ok(retired)
    }

    pub fn readback_status(&self, ticket: ReadbackTicket) -> Result<ReadbackStatus, Error> {
        self.check_device(ticket.destination.device)?;
        self.check_device(ticket.point.queue.device)?;
        if !self
            .resources
            .get(&ticket.destination)
            .is_some_and(|record| record.live && record.readback_versions.contains(&ticket))
        {
            return Ok(ReadbackStatus::Stale);
        }
        Ok(if self.is_complete(ticket.point) {
            ReadbackStatus::Ready
        } else {
            ReadbackStatus::Pending
        })
    }

    pub fn finish_publication(
        &mut self,
        point: CompletionPoint,
        outcome: PublicationOutcome,
    ) -> Result<(), Error> {
        self.queue(point.queue)?;
        let queue = self.queues.get_mut(&point.queue).unwrap();
        if point.serial > queue.completed {
            return Err(Error::InvalidCompletion);
        }
        let index = queue
            .pending_publications
            .iter()
            .position(|&serial| serial == point.serial)
            .ok_or(Error::InvalidPublication)?;
        queue.pending_publications.remove(index);
        if outcome == PublicationOutcome::Failed {
            let earliest = queue.first_failed_publication.get_or_insert(point.serial);
            *earliest = (*earliest).min(point.serial);
        }
        Ok(())
    }

    pub fn pending_submissions(&self, queue: QueueId) -> Result<usize, Error> {
        Ok(self.queue(queue)?.flights.len())
    }
}

impl<P> PreparedSubmission<'_, P> {
    pub fn point(&self) -> CompletionPoint {
        self.point
    }

    pub fn readback_plan(&self) -> &[PlannedReadback] {
        &self.readback_plan
    }

    pub fn readback_tickets(&self) -> &[ReadbackTicket] {
        &self.readbacks
    }

    pub fn require_publication(&mut self) -> Result<(), Error> {
        if self.readbacks.is_empty() {
            return Err(Error::InvalidPublication);
        }
        self.require_host_publication()
    }

    pub fn require_host_publication(&mut self) -> Result<(), Error> {
        if !self.publication_required {
            self.device
                .queues
                .get_mut(&self.point.queue)
                .unwrap()
                .pending_publications
                .try_reserve(1)
                .map_err(|_| Error::AllocationFailed)?;
            self.publication_required = true;
        }
        Ok(())
    }

    pub fn commit(self, retained: P) -> CompletionPoint {
        self.commit_with_readbacks(retained).point
    }

    pub fn commit_with_readbacks(self, retained: P) -> SubmissionReceipt {
        for (id, resource) in self.resources {
            *self.device.resources.get_mut(&id).unwrap() = resource;
        }
        for id in self.lists {
            self.device.lists.get_mut(&id).unwrap().last_execution = Some(self.point);
        }
        for (id, usage) in self.allocators {
            self.device.allocators.get_mut(&id).unwrap().usage = usage;
        }
        let queue = self.device.queues.get_mut(&self.point.queue).unwrap();
        queue.submitted = self.point.serial;
        queue.frontier = self.frontier;
        if self.publication_required {
            queue.pending_publications.push_back(self.point.serial);
        }
        queue.flights.push_back(Flight {
            serial: self.point.serial,
            retained,
        });
        SubmissionReceipt {
            point: self.point,
            readbacks: self.readbacks,
        }
    }
}
