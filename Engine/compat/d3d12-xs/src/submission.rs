use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    sync::{Arc, Mutex, MutexGuard},
    thread::{self, JoinHandle},
};

use sxng_command_state::{
    AllocatorId, DeviceState, Error, ListId, QueueId, QueueKind, SignalPoint, SignalVisibility,
};
use windows::{
    Win32::{
        Foundation::{CloseHandle, HANDLE},
        Graphics::Direct3D12::{
            D3D12_COMMAND_LIST_TYPE, D3D12_COMMAND_LIST_TYPE_COMPUTE, D3D12_COMMAND_LIST_TYPE_COPY,
            D3D12_COMMAND_LIST_TYPE_DIRECT, D3D12_FENCE_FLAG_NONE, ID3D12CommandQueue,
            ID3D12Device, ID3D12Fence,
        },
        System::Threading::{CreateEventW, SetEvent, WaitForSingleObject},
    },
    core::Interface,
};
use windows_sys::Win32::{
    Foundation::{E_FAIL, E_INVALIDARG, E_OUTOFMEMORY},
    System::LibraryLoader::{
        GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_PIN, GetModuleHandleExW,
    },
};

use super::{command_list::SubmissionList, fence::FenceValues};

pub(super) fn kind(native: D3D12_COMMAND_LIST_TYPE) -> Option<QueueKind> {
    match native {
        D3D12_COMMAND_LIST_TYPE_DIRECT => Some(QueueKind::Direct),
        D3D12_COMMAND_LIST_TYPE_COMPUTE => Some(QueueKind::Compute),
        D3D12_COMMAND_LIST_TYPE_COPY => Some(QueueKind::Copy),
        _ => None,
    }
}

pub(super) fn hresult(error: Error) -> i32 {
    match error {
        Error::AllocationFailed | Error::Overflow => E_OUTOFMEMORY,
        _ => E_INVALIDARG,
    }
}

struct WakeEvent(usize);

impl WakeEvent {
    fn new() -> Result<Self, i32> {
        unsafe { CreateEventW(None, false, false, None) }
            .map(|handle| Self(handle.0.expose_provenance()))
            .map_err(|error| error.code().0)
    }

    fn handle(&self) -> HANDLE {
        HANDLE(std::ptr::with_exposed_provenance_mut(self.0))
    }

    fn wake(&self) {
        let _ = unsafe { SetEvent(self.handle()) };
    }
}

impl Drop for WakeEvent {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.handle()) };
    }
}

struct NativeQueue {
    _host: ID3D12CommandQueue,
    completion: ID3D12Fence,
    signal_completion: ID3D12Fence,
    signal_serial: u64,
    signals: VecDeque<PendingSignal>,
    submitted: u64,
    observed: u64,
    retired: bool,
}

struct PendingSignal {
    marker: u64,
    point: SignalPoint,
    fence: Arc<FenceValues>,
    value: u64,
}

pub(super) struct Flight {
    _lists: Vec<SubmissionList>,
}

pub(super) struct Runtime {
    host: ID3D12Device,
    pub(super) tracker: DeviceState<Flight>,
    queues: BTreeMap<QueueId, NativeQueue>,
    retired_allocators: BTreeSet<AllocatorId>,
    failed: Option<i32>,
    stopping: bool,
}

struct Shared {
    state: Mutex<Runtime>,
    wake: WakeEvent,
}

pub(super) struct Commands {
    shared: Arc<Shared>,
    worker: Mutex<Option<JoinHandle<()>>>,
}

impl Commands {
    pub(super) fn new(host: &ID3D12Device) -> Result<Self, i32> {
        Ok(Self {
            shared: Arc::new(Shared {
                state: Mutex::new(Runtime {
                    host: host.clone(),
                    tracker: DeviceState::new().map_err(hresult)?,
                    queues: BTreeMap::new(),
                    retired_allocators: BTreeSet::new(),
                    failed: None,
                    stopping: false,
                }),
                wake: WakeEvent::new()?,
            }),
            worker: Mutex::new(None),
        })
    }

    pub(super) fn lock(&self) -> Result<MutexGuard<'_, Runtime>, i32> {
        let mut state = self.shared.state.lock().map_err(|_| E_FAIL)?;
        state.poll();
        match state.failed {
            Some(error) => Err(error),
            None => Ok(state),
        }
    }

    pub(super) fn retired_queue(&self, id: QueueId) {
        if let Ok(mut state) = self.shared.state.lock() {
            if let Some(queue) = state.queues.get_mut(&id) {
                queue.retired = true;
            }
            state.poll();
        }
        self.shared.wake.wake();
    }

    pub(super) fn retired_allocator(&self, id: AllocatorId) {
        if let Ok(mut state) = self.shared.state.lock() {
            state.retired_allocators.insert(id);
            state.poll();
        }
        self.shared.wake.wake();
    }

    pub(super) fn retired_list(&self, id: ListId) {
        if let Ok(mut state) = self.shared.state.lock() {
            let _ = state.tracker.release_list(id);
            state.poll();
        }
    }

    pub(super) fn start_worker(&self) -> Result<(), i32> {
        let mut worker = self.worker.lock().map_err(|_| E_FAIL)?;
        if worker.is_none() {
            let mut module = std::ptr::null_mut();
            if unsafe {
                GetModuleHandleExW(
                    GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_PIN,
                    Self::start_worker as *const u16,
                    &mut module,
                )
            } == 0
            {
                return Err(E_FAIL);
            }
            let shared = self.shared.clone();
            *worker = Some(
                thread::Builder::new()
                    .name("sxng-d3d12-retirement".into())
                    .spawn(move || shared.run())
                    .map_err(|_| E_FAIL)?,
            );
        }
        Ok(())
    }

    pub(super) fn signal_event(&self) -> HANDLE {
        self.shared.wake.handle()
    }

    pub(super) fn wake(&self) {
        self.shared.wake.wake();
    }
}

impl Drop for Commands {
    fn drop(&mut self) {
        let idle = self.shared.state.lock().is_ok_and(|mut state| {
            state.stopping = true;
            state.poll();
            !state.pending()
        });
        self.shared.wake.wake();
        if idle
            && let Ok(worker) = self.worker.get_mut()
            && let Some(worker) = worker.take()
        {
            let _ = worker.join();
        }
    }
}

impl Shared {
    fn run(&self) {
        loop {
            let timeout = {
                let Ok(mut state) = self.state.lock() else {
                    return;
                };
                state.poll();
                let pending = state.pending();
                if (state.stopping && !pending)
                    || (state.failed.is_some()
                        && unsafe { state.host.GetDeviceRemovedReason() }.is_err())
                {
                    return;
                }
                if pending { 20 } else { u32::MAX }
            };
            unsafe { WaitForSingleObject(self.wake.handle(), timeout) };
        }
    }
}

impl Runtime {
    fn pending(&self) -> bool {
        self.queues
            .values()
            .any(|queue| queue.observed < queue.submitted || !queue.signals.is_empty())
    }

    pub(super) fn register_queue(
        &mut self,
        native: &ID3D12CommandQueue,
        kind: QueueKind,
    ) -> Result<QueueId, i32> {
        let completion: ID3D12Fence = unsafe { self.host.CreateFence(0, D3D12_FENCE_FLAG_NONE) }
            .map_err(|error| error.code().0)?;
        let signal_completion: ID3D12Fence =
            unsafe { self.host.CreateFence(0, D3D12_FENCE_FLAG_NONE) }
                .map_err(|error| error.code().0)?;
        let id = self.tracker.create_queue(kind).map_err(hresult)?;
        self.queues.insert(
            id,
            NativeQueue {
                _host: native.clone(),
                completion,
                signal_completion,
                signal_serial: 0,
                signals: VecDeque::new(),
                submitted: 0,
                observed: 0,
                retired: false,
            },
        );
        Ok(id)
    }

    pub(super) fn signal(
        &mut self,
        id: QueueId,
        host: &ID3D12CommandQueue,
        fence: &Arc<FenceValues>,
        value: u64,
        event: HANDLE,
    ) -> Result<(), i32> {
        fence.status()?;
        let point = self.tracker.signal_point(id).map_err(hresult)?;
        let queue = self.queues.get_mut(&id).ok_or(E_INVALIDARG)?;
        let marker = queue
            .signal_serial
            .checked_add(1)
            .filter(|&value| value != u64::MAX)
            .ok_or(E_FAIL)?;
        queue.signals.try_reserve(1).map_err(|_| E_OUTOFMEMORY)?;
        unsafe { host.Signal(&fence.gpu, value) }.map_err(|error| error.code().0)?;
        if let Err(error) = unsafe { host.Signal(&queue.signal_completion, marker) } {
            fence.fail(error.code().0);
            self.failed = Some(error.code().0);
            return Err(error.code().0);
        }
        fence.queued();
        queue.signals.push_back(PendingSignal {
            marker,
            point,
            fence: fence.clone(),
            value,
        });
        queue.signal_serial = marker;
        let _ = unsafe { queue.signal_completion.SetEventOnCompletion(marker, event) };
        Ok(())
    }

    pub(super) fn wait(
        &mut self,
        id: QueueId,
        host: &ID3D12CommandQueue,
        fence: &Arc<FenceValues>,
        value: u64,
    ) -> Result<(), i32> {
        fence.status()?;
        let completed = unsafe { fence.gpu.GetCompletedValue() };
        if completed >= value {
            self.poll();
            if let Some(error) = self.failed {
                return Err(error);
            }
            fence.status()?;
        }
        let mut dependency = None;
        let mut producer = None;
        let mut publication_needed = false;
        let mut ambiguous = false;
        for (&source, queue) in &self.queues {
            for signal in &queue.signals {
                if !Arc::ptr_eq(&signal.fence, fence) || signal.value < value {
                    continue;
                }
                if completed >= value
                    && (signal.value != completed
                        || !signal
                            .point
                            .points()
                            .all(|point| self.tracker.is_complete(point)))
                {
                    continue;
                }
                ambiguous |= producer.is_some_and(|previous| previous != source);
                producer = Some(source);
                publication_needed |= self
                    .tracker
                    .signal_requires_publication(&signal.point)
                    .map_err(hresult)?;
                dependency.get_or_insert_with(|| {
                    (
                        queue.signal_completion.clone(),
                        signal.marker,
                        signal.point.clone(),
                    )
                });
            }
        }
        if publication_needed && ambiguous {
            return Err(E_INVALIDARG);
        }
        unsafe { host.Wait(&fence.gpu, value) }.map_err(|error| error.code().0)?;
        if publication_needed && let Some((marker, serial, point)) = dependency {
            if completed < value {
                unsafe { host.Wait(&marker, serial) }.map_err(|error| error.code().0)?;
            }
            self.tracker.wait_for(id, &point).map_err(hresult)?;
        }
        Ok(())
    }

    pub(super) fn execute(
        &mut self,
        id: QueueId,
        host: &ID3D12CommandQueue,
        lists: Vec<SubmissionList>,
        event: HANDLE,
    ) -> Result<(), i32> {
        let queue = self.queues.get_mut(&id).ok_or(E_INVALIDARG)?;
        let mut ids = Vec::<ListId>::new();
        let mut native = Vec::new();
        ids.try_reserve_exact(lists.len())
            .map_err(|_| E_OUTOFMEMORY)?;
        native
            .try_reserve_exact(lists.len())
            .map_err(|_| E_OUTOFMEMORY)?;
        for list in &lists {
            if self.tracker.list_generation(list.id).map_err(hresult)? != list.generation {
                return Err(E_INVALIDARG);
            }
            ids.push(list.id);
            native.push(list.native.as_raw());
        }
        let count = u32::try_from(native.len()).map_err(|_| E_INVALIDARG)?;
        let prepared = self.tracker.prepare_submission(id, &ids).map_err(hresult)?;
        if lists.iter().any(|list| !list.refresh()) {
            return Err(E_INVALIDARG);
        }
        let point = prepared.point();
        unsafe { (host.vtable().ExecuteCommandLists)(host.as_raw(), count, native.as_ptr()) };
        let signal = unsafe { host.Signal(&queue.completion, point.serial()) };
        prepared.commit(Flight { _lists: lists });
        queue.submitted = point.serial();
        if let Err(error) = signal {
            self.failed = Some(error.code().0);
            return Err(error.code().0);
        }
        let _ = unsafe { queue.completion.SetEventOnCompletion(point.serial(), event) };
        Ok(())
    }

    fn poll(&mut self) {
        let tracker = &mut self.tracker;
        let mut failure = None;
        for (&id, queue) in &mut self.queues {
            let completed = unsafe { queue.completion.GetCompletedValue() };
            if completed == u64::MAX {
                failure = Some(
                    unsafe { self.host.GetDeviceRemovedReason() }
                        .err()
                        .map_or(E_FAIL, |error| error.code().0),
                );
                continue;
            }
            if completed > queue.observed {
                match tracker.observe_completion(id, completed) {
                    Ok(retired) => {
                        queue.observed = completed;
                        drop(retired);
                    }
                    Err(error) => failure = Some(hresult(error)),
                }
            }
        }
        if self.failed.is_none() {
            self.failed = failure;
        }
        let removed = self
            .failed
            .filter(|_| unsafe { self.host.GetDeviceRemovedReason() }.is_err());
        for queue in self.queues.values_mut() {
            if queue.signals.is_empty() {
                continue;
            }
            let completed = unsafe { queue.signal_completion.GetCompletedValue() };
            if let Some(error) = removed.or((completed == u64::MAX).then_some(E_FAIL)) {
                for signal in queue.signals.drain(..) {
                    signal.fence.retire(Err(error));
                }
                continue;
            }
            while let Some(signal) = queue.signals.front() {
                if signal.marker > completed {
                    break;
                }
                let result = match tracker.signal_visibility(&signal.point) {
                    Ok(SignalVisibility::Ready) => Ok(signal.value),
                    Ok(SignalVisibility::Pending) => break,
                    Ok(SignalVisibility::PublicationFailed(_)) => Err(E_FAIL),
                    Err(error) => Err(hresult(error)),
                };
                let signal = queue.signals.pop_front().unwrap();
                signal.fence.retire(result);
            }
        }
        self.queues.retain(|&id, queue| {
            !queue.retired || !queue.signals.is_empty() || tracker.release_queue(id).is_err()
        });
        self.retired_allocators
            .retain(|&id| tracker.release_allocator(id).is_err());
    }
}
