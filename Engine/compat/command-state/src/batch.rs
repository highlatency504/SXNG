use std::collections::{BTreeMap, BTreeSet};

use crate::{
    tracker::{
        BufferUse, DeviceState, Frontier, Recorded, ResourceRecord, SplitState, SubState, include,
    },
    types::*,
};

#[derive(Clone, Copy)]
struct Use {
    state: State,
    mode: AccessMode,
    ordering: UavOrdering,
}

impl Use {
    fn merge(&mut self, next: Self) -> Result<(), Error> {
        if self.state == State::UNORDERED_ACCESS && next.state == self.state {
            self.mode = self.mode.merge(next.mode);
            if next.ordering == UavOrdering::Required {
                self.ordering = UavOrdering::Required;
            }
        } else if self.mode == AccessMode::Read && next.mode == AccessMode::Read {
            self.state = self
                .state
                .combine_reads(next.state)
                .map_err(|_| Error::InvalidAccess)?;
        } else {
            return Err(Error::InvalidAccess);
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
struct PendingBufferUse {
    range: ByteRange,
    required: Use,
}

pub(crate) struct Batch<'a, P> {
    device: &'a DeviceState<P>,
    kind: QueueKind,
    point: CompletionPoint,
    frontier: &'a Frontier,
    changes: BTreeMap<ResourceId, ResourceRecord>,
    touched: BTreeMap<ResourceId, BTreeSet<u32>>,
    pending_buffers: BTreeMap<ResourceId, Vec<PendingBufferUse>>,
}

impl<'a, P> Batch<'a, P> {
    pub(crate) fn new(
        device: &'a DeviceState<P>,
        kind: QueueKind,
        point: CompletionPoint,
        frontier: &'a Frontier,
    ) -> Self {
        Self {
            device,
            kind,
            point,
            frontier,
            changes: BTreeMap::new(),
            touched: BTreeMap::new(),
            pending_buffers: BTreeMap::new(),
        }
    }

    fn view(&self, id: ResourceId) -> Result<&ResourceRecord, Error> {
        self.device.check_device(id.device)?;
        self.changes
            .get(&id)
            .or_else(|| self.device.resources.get(&id))
            .ok_or(Error::UnknownResource)
    }

    fn live(&self, id: ResourceId) -> Result<&ResourceRecord, Error> {
        let record = self.view(id)?;
        if !record.live {
            return Err(Error::RetiredResource);
        }
        Ok(record)
    }

    fn edit(&mut self, id: ResourceId) -> Result<&mut ResourceRecord, Error> {
        self.device.check_device(id.device)?;
        if !self.changes.contains_key(&id) {
            let mut entry = self
                .device
                .resources
                .get(&id)
                .ok_or(Error::UnknownResource)?
                .clone();
            entry
                .buffer_uses
                .retain(|access| !self.device.is_complete(access.point));
            self.changes.insert(id, entry);
        }
        Ok(self.changes.get_mut(&id).unwrap())
    }

    fn check_usage(&self, id: ResourceId, exclusive: bool) -> Result<(), Error> {
        let usage = &self.view(id)?.usage;
        if let Some(writer) = usage.writer
            && !self.device.ordered(writer, self.point.queue, self.frontier)
        {
            return Err(Error::QueueHazard {
                resource: id,
                previous: writer,
            });
        }
        if exclusive {
            for (&queue, &serial) in &usage.readers {
                let previous = CompletionPoint { queue, serial };
                if !self
                    .device
                    .ordered(previous, self.point.queue, self.frontier)
                {
                    return Err(Error::QueueHazard {
                        resource: id,
                        previous,
                    });
                }
            }
        }
        Ok(())
    }

    fn touch_usage(&mut self, id: ResourceId, exclusive: bool) -> Result<(), Error> {
        self.check_usage(id, exclusive)?;
        let point = self.point;
        let record = self.edit(id)?;
        if exclusive {
            record.usage.writer = Some(point);
            record.usage.readers.clear();
            if let Some(range) = ByteRange::for_resource(record.desc, None)? {
                record.buffer_uses.clear();
                record.buffer_uses.push(BufferUse {
                    range,
                    point,
                    mode: AccessMode::Write,
                });
            }
        } else {
            include(&mut record.usage.readers, point.queue, point.serial);
        }
        Ok(())
    }

    fn touch_buffer_access(
        &mut self,
        id: ResourceId,
        mut range: ByteRange,
        mode: AccessMode,
    ) -> Result<(), Error> {
        let record = self.view(id)?;
        if mode.writes()
            && let Some(ticket) = record.readback_versions.iter().find(|ticket| {
                ticket.range.overlaps(range) && self.device.publication_pending(ticket.point)
            })
        {
            return Err(Error::PublicationInFlight {
                resource: id,
                previous: ticket.point,
            });
        }
        if mode.writes()
            && let Some(previous) = record.usage.writer
            && !self
                .device
                .ordered(previous, self.point.queue, self.frontier)
        {
            return Err(Error::QueueHazard {
                resource: id,
                previous,
            });
        }
        for previous in &record.buffer_uses {
            if range.overlaps(previous.range)
                && (mode.writes() || previous.mode.writes())
                && !self
                    .device
                    .ordered(previous.point, self.point.queue, self.frontier)
            {
                return Err(Error::QueueHazard {
                    resource: id,
                    previous: previous.point,
                });
            }
        }
        let point = self.point;
        let record = self.edit(id)?;
        if mode.writes() {
            record.usage.writer = Some(point);
            record
                .readback_versions
                .retain(|ticket| !ticket.range.overlaps(range));
        } else {
            include(&mut record.usage.readers, point.queue, point.serial);
        }
        record.buffer_uses.retain(|previous| {
            if previous.point == point
                && previous.mode == mode
                && range.adjacent_or_overlap(previous.range)
            {
                range = range.union(previous.range);
                false
            } else {
                true
            }
        });
        record.buffer_uses.push(BufferUse { range, point, mode });
        Ok(())
    }

    fn activate_alias(&mut self, id: ResourceId) -> Result<(), Error> {
        let record = self.live(id)?;
        let Some(placement) = record.desc.placement else {
            return Ok(());
        };
        if record.alias_active {
            return Ok(());
        }
        if let Some(group) = self.device.alias_groups.get(&placement.allocation) {
            for &other in group {
                if other == id {
                    continue;
                }
                let record = self.view(other)?;
                if !record
                    .desc
                    .placement
                    .is_some_and(|candidate| placement.overlaps(candidate))
                {
                    continue;
                }
                if record.alias_active {
                    return Err(Error::AliasConflict {
                        requested: id,
                        active: other,
                    });
                }
                self.check_usage(other, true)?;
            }
        }
        self.edit(id)?.alias_active = true;
        Ok(())
    }

    fn check_state_owner(&self, sub: SubState) -> Result<(), Error> {
        if let Some(class) = sub.class
            && class != self.kind.class()
        {
            return Err(Error::QueueClassMismatch);
        }
        if let Some(owner) = sub.owner
            && owner != self.point.queue
        {
            return Err(Error::WriteOwnership);
        }
        Ok(())
    }

    fn enhanced_access(
        id: ResourceId,
        index: u32,
        sub: &mut SubState,
        required: Use,
    ) -> Result<(), Error> {
        if let Some((state, mode)) = sub.enhanced_access {
            if state != required.state {
                if mode.writes() || required.mode.writes() {
                    return Err(Error::EnhancedBarrierRequired {
                        resource: id,
                        subresource: index,
                    });
                }
                let combined = state.combine_reads(required.state)?;
                sub.enhanced_access = Some((combined, AccessMode::Read));
            } else {
                sub.enhanced_access = Some((state, mode.merge(required.mode)));
            }
        } else {
            sub.enhanced_access = Some((required.state, required.mode));
        }
        Ok(())
    }

    fn pending_buffer_access(
        &mut self,
        id: ResourceId,
        mut range: ByteRange,
        required: Use,
        enhanced: bool,
    ) -> Result<(), Error> {
        let accesses = self.pending_buffers.entry(id).or_default();
        for previous in accesses.iter() {
            let prior = previous.required;
            if !range.overlaps(previous.range) || !(prior.mode.writes() || required.mode.writes()) {
                continue;
            }
            if prior.state == State::UNORDERED_ACCESS
                && required.state == State::UNORDERED_ACCESS
                && required.ordering == UavOrdering::Required
            {
                return Err(Error::UavBarrierRequired {
                    resource: id,
                    subresource: 0,
                });
            }
            if enhanced && prior.state != required.state {
                return Err(Error::EnhancedBarrierRequired {
                    resource: id,
                    subresource: 0,
                });
            }
        }
        accesses.retain(|previous| {
            let prior = previous.required;
            if prior.state == required.state
                && prior.mode == required.mode
                && prior.ordering == required.ordering
                && range.adjacent_or_overlap(previous.range)
            {
                range = range.union(previous.range);
                false
            } else {
                true
            }
        });
        accesses.push(PendingBufferUse { range, required });
        Ok(())
    }

    fn access(
        &mut self,
        id: ResourceId,
        index: u32,
        required: Use,
        range: Option<ByteRange>,
    ) -> Result<(), Error> {
        self.activate_alias(id)?;
        let record = self.live(id)?;
        let desc = record.desc;
        let mut sub = *record
            .states
            .get(index as usize)
            .ok_or(Error::InvalidRange)?;
        if sub.split.is_some() {
            return Err(Error::SplitPending);
        }
        if desc.memory == MemoryClass::Device {
            if !desc.kind.stateless() {
                for (&queue, &serial) in &record.usage.readers {
                    let previous = CompletionPoint { queue, serial };
                    if self.device.queue_class(queue) != Some(self.kind.class())
                        && !self
                            .device
                            .ordered(previous, self.point.queue, self.frontier)
                    {
                        return Err(Error::QueueHazard {
                            resource: id,
                            previous,
                        });
                    }
                }
            }
            if let Some(layout) = sub.layout {
                if !layout.allows_queue(self.kind) || !layout.supports(required.state) {
                    return Err(Error::LayoutAccessMismatch {
                        resource: id,
                        subresource: index,
                        layout,
                        access: required.state,
                    });
                }
                Self::enhanced_access(id, index, &mut sub, required)?;
            } else if sub.enhanced_buffer {
                sub.enhanced_access = Some((required.state, required.mode));
            } else {
                self.check_state_owner(sub)?;
                if sub.state.is_common() {
                    if !desc.can_promote(required.state) {
                        return Err(Error::StateMismatch {
                            resource: id,
                            subresource: index,
                            actual: sub.state,
                            expected: required.state,
                        });
                    }
                    sub.state = required.state;
                    sub.class = Some(self.kind.class());
                    sub.promoted = true;
                } else if sub.state != required.state
                    && !(sub.state.is_read()
                        && required.state.is_read()
                        && sub.state.contains(required.state))
                {
                    if sub.promoted && sub.state.is_read() && required.state.is_read() {
                        let combined = sub.state.combine_reads(required.state)?;
                        if !desc.can_promote(combined) || !self.kind.allows(combined) {
                            return Err(Error::StateMismatch {
                                resource: id,
                                subresource: index,
                                actual: sub.state,
                                expected: required.state,
                            });
                        }
                        sub.state = combined;
                    } else {
                        return Err(Error::StateMismatch {
                            resource: id,
                            subresource: index,
                            actual: sub.state,
                            expected: required.state,
                        });
                    }
                }
                if sub.state.is_write() {
                    sub.owner = Some(self.point.queue);
                }
            }
        } else if !sub.state.contains(required.state) {
            return Err(Error::StateMismatch {
                resource: id,
                subresource: index,
                actual: sub.state,
                expected: required.state,
            });
        }

        if range.is_none() && required.state == State::UNORDERED_ACCESS {
            if let Some(previous) = sub.last_uav {
                if required.ordering == UavOrdering::Required
                    && (previous.writes() || required.mode.writes())
                {
                    return Err(Error::UavBarrierRequired {
                        resource: id,
                        subresource: index,
                    });
                }
                sub.last_uav = Some(previous.merge(required.mode));
            } else {
                sub.last_uav = Some(required.mode);
            }
        }
        if let Some(range) = range {
            self.pending_buffer_access(id, range, required, sub.enhanced_buffer)?;
            self.touch_buffer_access(id, range, required.mode)?;
        } else {
            self.touch_usage(id, required.mode.writes())?;
        }
        self.edit(id)?.states[index as usize] = sub;
        self.touched.entry(id).or_default().insert(index);
        Ok(())
    }

    fn accesses(&mut self, accesses: &[Access]) -> Result<(), Error> {
        let mut uses = BTreeMap::<(ResourceId, u32), Use>::new();
        let mut buffers: Vec<(ResourceId, ByteRange, Use)> = Vec::new();
        for access in accesses {
            let desc = self.live(access.resource)?.desc;
            for index in access.subresources.expand(desc.kind.subresources())? {
                let next = Use {
                    state: access.state,
                    mode: access.mode,
                    ordering: access.uav_ordering,
                };
                if let Some(mut range) = ByteRange::for_resource(desc, access.buffer_range)? {
                    let mut merged = next;
                    let mut position = 0;
                    while position < buffers.len() {
                        let (resource, prior_range, prior_use) = buffers[position];
                        if resource == access.resource && range.overlaps(prior_range) {
                            merged.merge(prior_use)?;
                            range = range.union(prior_range);
                            buffers.swap_remove(position);
                            position = 0;
                        } else {
                            position += 1;
                        }
                    }
                    buffers.push((access.resource, range, merged));
                    continue;
                }
                match uses.entry((access.resource, index)) {
                    std::collections::btree_map::Entry::Vacant(slot) => {
                        slot.insert(next);
                    }
                    std::collections::btree_map::Entry::Occupied(mut slot) => {
                        slot.get_mut().merge(next)?
                    }
                }
            }
        }
        for ((resource, index), required) in uses {
            self.access(resource, index, required, None)?;
        }
        for (resource, range, required) in buffers {
            self.access(resource, 0, required, Some(range))?;
        }
        Ok(())
    }

    pub(crate) fn plan_readback(&mut self, copy: ReadbackCopy) -> Result<PlannedReadback, Error> {
        let source = self.live(copy.source)?;
        let destination = self.live(copy.destination)?;
        if source.desc.memory != MemoryClass::Device
            || destination.desc.memory != MemoryClass::Readback
        {
            return Err(Error::InvalidAccess);
        }
        let source_range = ByteRange::for_resource(
            source.desc,
            Some(ByteRange::new(copy.source_offset, copy.bytes)?),
        )?
        .ok_or(Error::InvalidAccess)?;
        let destination_range = ByteRange::for_resource(
            destination.desc,
            Some(ByteRange::new(copy.destination_offset, copy.bytes)?),
        )?
        .ok_or(Error::InvalidAccess)?;
        let sub = source.states[0];
        let barrier = if sub.enhanced_buffer {
            let mut producers = ReadbackProducers::default();
            let pending = self.pending_buffers.get(&copy.source);
            let overlaps_write = pending.into_iter().flatten().any(|previous| {
                previous.required.mode.writes() && previous.range.overlaps(source_range)
            });
            if overlaps_write {
                for previous in pending
                    .into_iter()
                    .flatten()
                    .filter(|previous| previous.required.mode.writes())
                {
                    producers.include(previous.required.state);
                }
            }
            if producers.is_empty() {
                None
            } else {
                self.enhanced_buffer(copy.source)?;
                Some(ReadbackBarrier::EnhancedBuffer {
                    resource: copy.source,
                    producers,
                })
            }
        } else if !sub.state.is_common()
            && !(sub.state.is_read() && sub.state.contains(State::COPY_SOURCE))
        {
            self.transition(
                copy.source,
                Subresources::All,
                sub.state,
                State::COPY_SOURCE,
                Split::None,
            )?;
            Some(ReadbackBarrier::LegacyTransition {
                resource: copy.source,
                before: sub.state,
            })
        } else {
            None
        };
        self.access(
            copy.source,
            0,
            Use {
                state: State::COPY_SOURCE,
                mode: AccessMode::Read,
                ordering: UavOrdering::Required,
            },
            Some(source_range),
        )?;
        self.access(
            copy.destination,
            0,
            Use {
                state: State::COPY_DEST,
                mode: AccessMode::Write,
                ordering: UavOrdering::Required,
            },
            Some(destination_range),
        )?;
        let point = self.point;
        self.edit(copy.destination)?
            .readback_versions
            .push(ReadbackTicket {
                destination: copy.destination,
                range: destination_range,
                point,
            });
        Ok(PlannedReadback { copy, barrier })
    }

    fn transition(
        &mut self,
        id: ResourceId,
        selection: Subresources,
        before: State,
        after: State,
        split: Split,
    ) -> Result<(), Error> {
        self.activate_alias(id)?;
        let desc = self.live(id)?.desc;
        for index in selection.expand(desc.kind.subresources())? {
            let mut sub = self.live(id)?.states[index as usize];
            if sub.layout.is_some() || sub.enhanced_buffer {
                if sub.enhanced_access.is_some()
                    || sub.layout.is_some_and(|layout| layout != Layout::Common)
                {
                    return Err(Error::BarrierModelMismatch);
                }
                sub.layout = None;
                sub.enhanced_buffer = false;
            }
            if let Some(pending) = sub.split {
                if split != Split::End {
                    return Err(Error::SplitPending);
                }
                if pending.before != before
                    || pending.after != after
                    || pending.queue != self.point.queue
                {
                    return Err(Error::SplitMismatch);
                }
            } else {
                if split == Split::End {
                    return Err(Error::SplitMismatch);
                }
                self.check_state_owner(sub)?;
                if sub.state != before && !(sub.state.is_common() && desc.can_promote(before)) {
                    return Err(Error::StateMismatch {
                        resource: id,
                        subresource: index,
                        actual: sub.state,
                        expected: before,
                    });
                }
            }
            self.touch_usage(id, true)?;
            self.pending_buffers.remove(&id);
            if split == Split::Begin {
                sub.split = Some(SplitState {
                    before,
                    after,
                    queue: self.point.queue,
                });
            } else {
                sub = SubState {
                    state: after,
                    layout: None,
                    enhanced_buffer: false,
                    enhanced_access: None,
                    class: (!after.is_common()).then_some(self.kind.class()),
                    owner: after.is_write().then_some(self.point.queue),
                    promoted: false,
                    split: None,
                    last_uav: None,
                };
            }
            self.edit(id)?.states[index as usize] = sub;
            self.touched.entry(id).or_default().insert(index);
        }
        Ok(())
    }

    fn uav(&mut self, resource: Option<ResourceId>) -> Result<(), Error> {
        if let Some(id) = resource {
            if self
                .live(id)?
                .states
                .iter()
                .any(|state| state.layout.is_some() || state.enhanced_buffer)
            {
                return Err(Error::BarrierModelMismatch);
            }
            if self
                .live(id)?
                .states
                .iter()
                .any(|state| state.split.is_some())
            {
                return Err(Error::SplitPending);
            }
            self.check_usage(id, true)?;
            self.pending_buffers.remove(&id);
            for state in &mut self.edit(id)?.states {
                state.last_uav = None;
            }
        } else {
            for (id, accesses) in &mut self.pending_buffers {
                if !self.changes[id].states[0].enhanced_buffer {
                    accesses
                        .retain(|use_record| use_record.required.state != State::UNORDERED_ACCESS);
                }
            }
            for resource in self.changes.values_mut() {
                for state in &mut resource.states {
                    if state.layout.is_none() && !state.enhanced_buffer {
                        state.last_uav = None;
                    }
                }
            }
        }
        Ok(())
    }

    fn enhanced_texture(
        &mut self,
        id: ResourceId,
        selection: Subresources,
        before: Layout,
        after: Layout,
        discard: bool,
    ) -> Result<(), Error> {
        if after != Layout::Undefined {
            self.activate_alias(id)?;
        }
        let desc = self.live(id)?.desc;
        for index in selection.expand(desc.kind.subresources())? {
            let sub = self.live(id)?.states[index as usize];
            if sub.split.is_some() {
                return Err(Error::SplitPending);
            }
            let actual = if let Some(layout) = sub.layout {
                layout
            } else if sub.state.is_common() {
                Layout::Common
            } else {
                return Err(Error::BarrierModelMismatch);
            };
            if actual != before && !(before == Layout::Undefined && discard) {
                return Err(Error::LayoutMismatch {
                    resource: id,
                    subresource: index,
                    actual,
                    expected: before,
                });
            }
            self.touch_usage(id, true)?;
            self.edit(id)?.states[index as usize] = SubState {
                state: State::COMMON,
                layout: Some(after),
                enhanced_buffer: false,
                enhanced_access: None,
                class: None,
                owner: None,
                promoted: false,
                split: None,
                last_uav: None,
            };
            self.touched.entry(id).or_default().insert(index);
        }
        if after == Layout::Undefined
            && self
                .live(id)?
                .states
                .iter()
                .all(|state| state.layout == Some(Layout::Undefined))
        {
            self.edit(id)?.alias_active = false;
        }
        Ok(())
    }

    fn enhanced_buffer(&mut self, id: ResourceId) -> Result<(), Error> {
        self.activate_alias(id)?;
        let sub = self.live(id)?.states[0];
        if sub.split.is_some() {
            return Err(Error::SplitPending);
        }
        if !sub.state.is_common() {
            return Err(Error::BarrierModelMismatch);
        }
        self.touch_usage(id, true)?;
        self.pending_buffers.remove(&id);
        let sub = &mut self.edit(id)?.states[0];
        sub.enhanced_buffer = true;
        sub.enhanced_access = None;
        sub.last_uav = None;
        Ok(())
    }

    fn enhanced_global(&mut self) {
        self.pending_buffers.clear();
        for resource in self.changes.values_mut() {
            for sub in &mut resource.states {
                sub.last_uav = None;
                sub.enhanced_access = None;
            }
        }
    }

    fn set_alias(&mut self, id: ResourceId, active: bool) -> Result<(), Error> {
        if self
            .view(id)?
            .states
            .iter()
            .any(|state| state.split.is_some())
        {
            return Err(Error::SplitPending);
        }
        self.touch_usage(id, true)?;
        self.pending_buffers.remove(&id);
        let resource = self.edit(id)?;
        resource.readback_versions.clear();
        resource.alias_active = active;
        for state in &mut resource.states {
            state.last_uav = None;
        }
        Ok(())
    }

    fn alias(
        &mut self,
        before: Option<ResourceId>,
        after: Option<ResourceId>,
    ) -> Result<(), Error> {
        if let Some(id) = before {
            self.live(id)?;
        }
        if let Some(id) = after {
            let placement = self.live(id)?.desc.placement.ok_or(Error::InvalidAlias)?;
            let mut removed = BTreeSet::new();
            if let Some(group) = self.device.alias_groups.get(&placement.allocation) {
                for &other in group {
                    if other == id {
                        continue;
                    }
                    let record = self.view(other)?;
                    if !record
                        .desc
                        .placement
                        .is_some_and(|candidate| placement.overlaps(candidate))
                    {
                        continue;
                    }
                    self.check_usage(other, true)?;
                    if record.alias_active {
                        if let Some(named) = before
                            && named != other
                        {
                            return Err(Error::AliasConflict {
                                requested: id,
                                active: other,
                            });
                        }
                        removed.insert(other);
                    }
                }
            }
            if let Some(named) = before {
                removed.insert(named);
            }
            for old in removed {
                self.set_alias(old, false)?;
            }
            self.set_alias(id, true)?;
            return Ok(());
        }
        if let Some(id) = before {
            return self.set_alias(id, false);
        }

        let mut active = Vec::new();
        for group in self.device.alias_groups.values() {
            for &id in group {
                let record = self.view(id)?;
                if record.alias_active
                    && self.check_usage(id, true).is_ok()
                    && record.states.iter().all(|state| state.split.is_none())
                {
                    active.push(id);
                }
            }
        }
        for id in active {
            self.set_alias(id, false)?;
        }
        Ok(())
    }

    pub(crate) fn apply(&mut self, command: &Recorded) -> Result<(), Error> {
        match command {
            Recorded::Accesses(accesses) => self.accesses(accesses),
            Recorded::GlobalSync => {
                self.enhanced_global();
                Ok(())
            }
            Recorded::Barriers(barriers) => {
                for barrier in barriers {
                    match *barrier {
                        Barrier::Transition {
                            resource,
                            subresources,
                            before,
                            after,
                            split,
                        } => self.transition(resource, subresources, before, after, split)?,
                        Barrier::Uav(resource) => self.uav(resource)?,
                        Barrier::Alias { before, after } => self.alias(before, after)?,
                        Barrier::EnhancedTexture {
                            resource,
                            subresources,
                            before,
                            after,
                            discard,
                        } => {
                            self.enhanced_texture(resource, subresources, before, after, discard)?
                        }
                        Barrier::EnhancedBuffer(resource) => self.enhanced_buffer(resource)?,
                        Barrier::EnhancedGlobal => self.enhanced_global(),
                    }
                }
                Ok(())
            }
        }
    }

    pub(crate) fn finish(mut self) -> BTreeMap<ResourceId, ResourceRecord> {
        for (&id, resource) in &mut self.changes {
            if let Some(touched) = self.touched.get(&id) {
                for &index in touched {
                    let sub = &mut resource.states[index as usize];
                    if resource.desc.memory == MemoryClass::Device
                        && sub.split.is_none()
                        && sub.layout.is_none()
                        && !sub.enhanced_buffer
                        && (self.kind == QueueKind::Copy
                            || resource.desc.kind.stateless()
                            || (sub.promoted && sub.state.is_read()))
                    {
                        sub.decay();
                    }
                }
            }
            for sub in &mut resource.states {
                sub.last_uav = None;
                sub.enhanced_access = None;
            }
        }
        self.changes
    }
}
