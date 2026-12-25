use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    sync::{Arc, mpsc},
};

use super::{
    AllocatorId, E_FAIL, E_INVALIDARG, E_OUTOFMEMORY, FenceValues, HANDLE, ListId, NativeQueue,
    QueueId, Runtime, SignalPoint, SignalVisibility, SubmissionList, hresult,
};
use crate::{command_list::CapturedWait, page_pool::PageMappings};

type PresentResult = Result<(), i32>;

pub(super) enum Action {
    Execute(Vec<SubmissionList>),
    WaitValue(ValueGate),
    Signal(Arc<FenceValues>, u64),
    WaitFence(Arc<FenceValues>, u64),
    MapPages(PageMappings, Option<(SignalPoint, u64)>),
    Present(mpsc::SyncSender<PresentResult>),
}

pub(super) struct ValueGate {
    condition: CapturedWait,
    preceding: Option<SignalPoint>,
}

pub(super) fn lists(
    queues: &BTreeMap<QueueId, NativeQueue>,
) -> impl Iterator<Item = &SubmissionList> {
    queues.values().flat_map(|queue| {
        queue
            .actions
            .iter()
            .filter_map(|action| match action {
                Action::Execute(lists) => Some(lists.as_slice()),
                _ => None,
            })
            .flatten()
    })
}

impl NativeQueue {
    fn deferred(&self) -> bool {
        self.presenting || !self.actions.is_empty()
    }

    fn defer(&mut self, action: Action) -> Result<(), i32> {
        self.actions.try_reserve(1).map_err(|_| E_OUTOFMEMORY)?;
        self.actions.push_back(action);
        Ok(())
    }

    fn cancel_actions(&mut self, error: i32) {
        for action in self.actions.drain(..) {
            match action {
                Action::Signal(fence, _) => fence.retire(Err(error)),
                Action::Present(ready) => {
                    let _ = ready.send(Err(error));
                }
                _ => {}
            }
        }
    }
}

impl Runtime {
    pub(crate) fn map_pages(
        &mut self,
        id: QueueId,
        mappings: PageMappings,
        event: HANDLE,
    ) -> Result<(), i32> {
        let queue = self.queues.get_mut(&id).ok_or(E_INVALIDARG)?;
        queue.defer(Action::MapPages(mappings, None))?;
        self.advance_queue(id, event)
            .inspect_err(|&error| self.fail_deferred(error))
    }

    pub(crate) fn list_queued(&self, id: ListId) -> bool {
        lists(&self.queues).any(|list| list.id == id)
    }

    pub(crate) fn allocator_queued(&self, id: AllocatorId) -> bool {
        lists(&self.queues).any(|list| list.allocator == id)
    }

    pub(crate) fn execute(
        &mut self,
        id: QueueId,
        lists: Vec<SubmissionList>,
        event: HANDLE,
    ) -> Result<(), i32> {
        let queue = self.queues.get(&id).ok_or(E_INVALIDARG)?;
        if !queue.deferred() && !lists.iter().any(SubmissionList::has_wait) {
            let host = queue.host.clone();
            if lists.iter().any(|list| self.list_queued(list.id)) {
                return Err(E_INVALIDARG);
            }
            return self.submit_lists(id, &host, lists, event);
        }

        let mut ids = BTreeSet::new();
        for list in &lists {
            if !ids.insert(list.id)
                || self.list_queued(list.id)
                || self.tracker.list_generation(list.id).map_err(hresult)? != list.generation
            {
                return Err(E_INVALIDARG);
            }
        }

        let mut actions = VecDeque::new();
        let mut batch = Vec::new();
        for list in lists {
            if let Some(condition) = list.capture_wait()? {
                if !batch.is_empty() {
                    actions.try_reserve(1).map_err(|_| E_OUTOFMEMORY)?;
                    actions.push_back(Action::Execute(std::mem::take(&mut batch)));
                }
                actions.try_reserve(1).map_err(|_| E_OUTOFMEMORY)?;
                actions.push_back(Action::WaitValue(ValueGate {
                    condition,
                    preceding: None,
                }));
            }
            batch.try_reserve(1).map_err(|_| E_OUTOFMEMORY)?;
            batch.push(list);
        }
        actions.try_reserve(1).map_err(|_| E_OUTOFMEMORY)?;
        actions.push_back(Action::Execute(batch));
        let queue = self.queues.get_mut(&id).ok_or(E_INVALIDARG)?;
        queue
            .actions
            .try_reserve(actions.len())
            .map_err(|_| E_OUTOFMEMORY)?;
        queue.actions.append(&mut actions);
        self.advance_queue(id, event)
            .inspect_err(|&error| self.fail_deferred(error))
    }

    pub(crate) fn signal(
        &mut self,
        id: QueueId,
        fence: &Arc<FenceValues>,
        value: u64,
        event: HANDLE,
    ) -> Result<(), i32> {
        fence.status()?;
        let queue = self.queues.get_mut(&id).ok_or(E_INVALIDARG)?;
        if queue.deferred() {
            queue.defer(Action::Signal(fence.clone(), value))?;
            fence.queued();
            return Ok(());
        }
        let host = queue.host.clone();
        fence.queued();
        self.submit_signal(id, &host, fence, value, event)
            .inspect_err(|&error| fence.retire(Err(error)))
    }

    pub(crate) fn wait(
        &mut self,
        id: QueueId,
        fence: &Arc<FenceValues>,
        value: u64,
    ) -> Result<(), i32> {
        fence.status()?;
        let pending_signal = self.signal_deferred(fence, value);
        let queue = self.queues.get_mut(&id).ok_or(E_INVALIDARG)?;
        if queue.deferred() || pending_signal {
            return queue.defer(Action::WaitFence(fence.clone(), value));
        }
        let host = queue.host.clone();
        self.submit_wait(id, &host, fence, value)
    }

    pub(crate) fn begin_present(
        &mut self,
        id: QueueId,
    ) -> Result<Option<mpsc::Receiver<PresentResult>>, i32> {
        let queue = self.queues.get_mut(&id).ok_or(E_INVALIDARG)?;
        if !queue.deferred() {
            queue.presenting = true;
            return Ok(None);
        }
        let (ready, result) = mpsc::sync_channel(1);
        queue.defer(Action::Present(ready))?;
        Ok(Some(result))
    }

    fn signal_deferred(&self, fence: &Arc<FenceValues>, value: u64) -> bool {
        self.queues.values().any(|queue| {
            queue.actions.iter().any(|action| {
                matches!(action, Action::Signal(pending, next) if *next >= value && Arc::ptr_eq(fence, pending))
            })
        }) && unsafe { fence.gpu.GetCompletedValue() } < value
    }

    fn advance_queue(&mut self, id: QueueId, event: HANDLE) -> Result<(), i32> {
        loop {
            let queue = self.queues.get(&id).ok_or(E_INVALIDARG)?;
            if queue.presenting {
                return Ok(());
            }
            match queue.actions.front() {
                None => return Ok(()),
                Some(Action::WaitValue(_)) => {
                    let queue = self.queues.get_mut(&id).unwrap();
                    let Some(Action::WaitValue(gate)) = queue.actions.front_mut() else {
                        unreachable!()
                    };
                    if gate.preceding.is_none() {
                        gate.preceding = Some(self.tracker.signal_point(id).map_err(hresult)?);
                    }
                    match self
                        .tracker
                        .signal_visibility(gate.preceding.as_ref().unwrap())
                        .map_err(hresult)?
                    {
                        SignalVisibility::Pending => return Ok(()),
                        SignalVisibility::PublicationFailed(_) => return Err(E_FAIL),
                        SignalVisibility::Ready => {}
                    }
                    if !gate.condition.ready()? {
                        return Ok(());
                    }
                }
                Some(Action::WaitFence(fence, value)) if self.signal_deferred(fence, *value) => {
                    return Ok(());
                }
                Some(Action::MapPages(_, _)) => {
                    let queue = self.queues.get_mut(&id).unwrap();
                    let Some(Action::MapPages(_, gate)) = queue.actions.front_mut() else {
                        unreachable!()
                    };
                    let (point, marker) = if let Some(gate) = gate {
                        gate
                    } else {
                        let point = self.tracker.signal_point(id).map_err(hresult)?;
                        let marker = queue
                            .signal_serial
                            .checked_add(1)
                            .filter(|&value| value != u64::MAX)
                            .ok_or(E_FAIL)?;
                        unsafe { queue.host.Signal(&queue.signal_completion, marker) }
                            .map_err(|error| error.code().0)?;
                        queue.signal_serial = marker;
                        let _ =
                            unsafe { queue.signal_completion.SetEventOnCompletion(marker, event) };
                        gate.insert((point, marker))
                    };
                    let completed = unsafe { queue.signal_completion.GetCompletedValue() };
                    if completed == u64::MAX {
                        return Err(E_FAIL);
                    }
                    if completed < *marker {
                        return Ok(());
                    }
                    match self.tracker.signal_visibility(point).map_err(hresult)? {
                        SignalVisibility::Pending => return Ok(()),
                        SignalVisibility::PublicationFailed(_) => return Err(E_FAIL),
                        SignalVisibility::Ready => {}
                    }
                }
                _ => {}
            }
            let queue = self.queues.get_mut(&id).unwrap();
            let host = queue.host.clone();
            match queue.actions.pop_front().unwrap() {
                Action::Execute(lists) => self.submit_lists(id, &host, lists, event)?,
                Action::Signal(fence, value) => {
                    self.submit_signal(id, &host, &fence, value, event)
                        .inspect_err(|&error| fence.retire(Err(error)))?;
                }
                Action::WaitFence(fence, value) => self.submit_wait(id, &host, &fence, value)?,
                Action::MapPages(mappings, _) => mappings.apply()?,
                Action::Present(ready) => {
                    queue.presenting = ready.send(Ok(())).is_ok();
                }
                Action::WaitValue(_) => {}
            }
        }
    }

    fn fail_deferred(&mut self, error: i32) {
        self.failed.get_or_insert(error);
        for queue in self.queues.values_mut() {
            queue.cancel_actions(error);
        }
    }

    pub(super) fn advance_queues(&mut self, event: HANDLE) {
        if self.stopping || self.failed.is_some() {
            for queue in self.queues.values_mut() {
                queue.cancel_actions(self.failed.unwrap_or(E_FAIL));
            }
            return;
        }
        let ready: Vec<_> = self
            .queues
            .iter()
            .filter_map(|(&id, queue)| {
                (!queue.presenting && !queue.actions.is_empty()).then_some(id)
            })
            .collect();
        for id in ready {
            if let Err(error) = self.advance_queue(id, event) {
                self.fail_deferred(error);
                break;
            }
        }
    }
}
