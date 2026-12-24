use std::{
    collections::VecDeque,
    io,
    sync::{Arc, Condvar, Mutex, MutexGuard, atomic::Ordering::Relaxed},
};

use windows_sys::Win32::Foundation::{E_INVALIDARG, S_OK};

use super::{
    abi::{AUTO_SUBMIT_DISABLED, QueueDesc1},
    event::Event,
    failure::ErrorLog,
    fence::Fence,
    lock,
    metrics::{Held, METRICS, Priority, QueueMetrics, count},
    request::{ReadRequest, Source},
    scheduler,
    status_array::Statuses,
    storage_file::FileUse,
    wait,
};

pub(super) enum Entry {
    Read(Read),
    Status {
        statuses: Option<Arc<Statuses>>,
        array: usize,
        index: u32,
    },
    Signal {
        fence: Option<Fence>,
        value: u64,
    },
    Event(Option<Event>),
}

pub(super) struct Read {
    request: Arc<ReadRequest>,
    file: Option<FileUse>,
    progress: Progress,
}

#[derive(Clone, Copy)]
enum Progress {
    Waiting,
    Running,
    Finished(i32),
}

pub(super) struct Job {
    sequence: u64,
    pub request: Arc<ReadRequest>,
    pub file: Option<FileUse>,
}

pub(super) struct Occupancy {
    pub empty_slots: u16,
    pub until_auto_submit: u16,
}

pub(super) struct QueueCore {
    pub priority: Priority,
    pub errors: ErrorLog,
    limit: usize,
    auto_submit: Option<usize>,
    metrics: &'static QueueMetrics,
    state: Mutex<State>,
    space: Condvar,
    idle: Condvar,
}

struct State {
    entries: VecDeque<Entry>,
    front: u64,
    cursor: u64,
    submitted: usize,
    since_submit: usize,
    failure: i32,
    retiring: bool,
    closed: bool,
    open: Option<Held>,
}

impl Read {
    pub(super) fn new(request: ReadRequest, verdict: Result<(), i32>) -> Self {
        Self {
            request: Arc::new(request),
            file: None,
            progress: verdict.map_or_else(Progress::Finished, |()| Progress::Waiting),
        }
    }

    fn submit(&mut self, metrics: &QueueMetrics) {
        count(&metrics.requests);
        metrics
            .source_bytes
            .fetch_add(self.request.source_size.into(), Relaxed);
        metrics
            .destination_bytes
            .fetch_add(self.request.destination_size.into(), Relaxed);
        if let (Progress::Waiting, Source::File { core, .. }) =
            (self.progress, &self.request.source)
        {
            match core.begin() {
                Ok(file) => self.file = Some(file),
                Err(error) => self.progress = Progress::Finished(error),
            }
        }
    }

    fn cancel(&mut self) {
        match self.progress {
            Progress::Waiting => {
                self.file = None;
                self.progress = Progress::Finished(S_OK);
            }
            Progress::Running => self.request.cancel(),
            Progress::Finished(_) => {}
        }
    }
}

impl Entry {
    fn is_complete(&self) -> bool {
        !matches!(
            self,
            Self::Read(Read {
                progress: Progress::Waiting | Progress::Running,
                ..
            })
        )
    }

    fn is_waiting(&self) -> bool {
        matches!(
            self,
            Self::Read(Read {
                progress: Progress::Waiting,
                ..
            })
        )
    }
}

impl QueueCore {
    pub(super) fn new(desc: &QueueDesc1, priority: Priority) -> io::Result<Self> {
        let metrics = METRICS.queue(priority);
        let errors = ErrorLog::new()?;
        count(&metrics.opened);
        let capacity = usize::from(desc.base.capacity);
        Ok(Self {
            priority,
            errors,
            limit: capacity - 1,
            auto_submit: (desc.options & AUTO_SUBMIT_DISABLED == 0).then_some(capacity / 2),
            metrics,
            state: Mutex::new(State {
                entries: VecDeque::with_capacity(capacity - 1),
                front: 0,
                cursor: 0,
                submitted: 0,
                since_submit: 0,
                failure: S_OK,
                retiring: false,
                closed: false,
                open: Some(metrics.queues.hold(1)),
            }),
            space: Condvar::new(),
            idle: Condvar::new(),
        })
    }

    pub(super) fn enqueue(self: &Arc<Self>, entry: Entry) {
        let mut state = lock(&self.state);
        while state.entries.len() >= self.limit && !state.closed {
            state = wait(&self.space, state);
        }
        if state.closed {
            return;
        }
        match &entry {
            Entry::Status {
                statuses, index, ..
            } => {
                count(&self.metrics.statuses);
                if let Some(statuses) = statuses {
                    statuses.begin(*index);
                }
            }
            Entry::Signal { .. } => count(&self.metrics.fences),
            Entry::Read(_) | Entry::Event(_) => {}
        }
        state.entries.push_back(entry);
        state.since_submit += 1;
        if self
            .auto_submit
            .is_some_and(|threshold| state.since_submit >= threshold)
        {
            self.submit_locked(state);
        }
    }

    pub(super) fn submit(self: &Arc<Self>) {
        self.submit_locked(lock(&self.state));
    }

    fn submit_locked(self: &Arc<Self>, mut state: MutexGuard<'_, State>) {
        let start = state.submitted;
        for entry in state.entries.range_mut(start..) {
            if let Entry::Read(read) = entry {
                read.submit(self.metrics);
            }
        }
        state.submitted = state.entries.len();
        state.since_submit = 0;
        let runnable = state.seek();
        drop(state);
        if runnable {
            scheduler::announce(self);
        }
        self.retire();
    }

    pub(super) fn cancel(&self, mask: u64, value: u64) {
        for entry in &mut lock(&self.state).entries {
            if let Entry::Read(read) = entry
                && read.request.matches(mask, value)
            {
                read.cancel();
            }
        }
        self.retire();
    }

    pub(super) fn close(self: &Arc<Self>) {
        let mut state = lock(&self.state);
        state.closed = true;
        self.space.notify_all();
        self.submit_locked(state);
        state = lock(&self.state);
        while !state.entries.is_empty() || state.retiring {
            state = wait(&self.idle, state);
        }
        state.open = None;
    }

    pub(super) fn occupancy(&self) -> Occupancy {
        let state = lock(&self.state);
        Occupancy {
            empty_slots: (self.limit - state.entries.len()) as u16,
            until_auto_submit: self
                .auto_submit
                .map_or(0, |threshold| threshold - state.since_submit)
                as u16,
        }
    }

    pub(super) fn next(&self) -> (Option<Job>, bool) {
        let mut state = lock(&self.state);
        if !state.seek() {
            return (None, false);
        }
        let sequence = state.cursor;
        let index = (sequence - state.front) as usize;
        let job = match &mut state.entries[index] {
            Entry::Read(read) => {
                read.progress = Progress::Running;
                Some(Job {
                    sequence,
                    request: Arc::clone(&read.request),
                    file: read.file.take(),
                })
            }
            _ => None,
        };
        (job, state.seek())
    }

    pub(super) fn complete(&self, job: Job, result: i32) {
        let Job {
            sequence,
            request,
            file,
        } = job;
        drop(file);
        drop(request);
        let mut state = lock(&self.state);
        let index = (sequence - state.front) as usize;
        if let Entry::Read(read) = &mut state.entries[index] {
            read.progress = Progress::Finished(result);
        }
        drop(state);
        self.retire();
    }

    pub(super) fn hold_pending(&self) -> Held {
        self.metrics.pending.hold(1)
    }

    fn retire(&self) {
        let mut state = lock(&self.state);
        if state.retiring {
            return;
        }
        state.retiring = true;
        while state.submitted != 0 && state.entries.front().is_some_and(Entry::is_complete) {
            let Some(entry) = state.entries.pop_front() else {
                break;
            };
            state.front += 1;
            state.submitted -= 1;
            let failure = state.failure;
            drop(state);
            self.space.notify_all();
            let failure = self.finish(entry, failure);
            state = lock(&self.state);
            state.failure = failure;
        }
        state.retiring = false;
        if state.entries.is_empty() {
            self.idle.notify_all();
        }
    }

    fn finish(&self, entry: Entry, failure: i32) -> i32 {
        match entry {
            Entry::Read(Read {
                request,
                progress: Progress::Finished(result),
                ..
            }) if result != S_OK => {
                self.errors.request(result, || request.describe());
                if failure == S_OK { result } else { failure }
            }
            Entry::Read(_) => failure,
            Entry::Status {
                statuses,
                array,
                index,
            } => {
                if statuses.is_some_and(|statuses| statuses.complete(index, failure)) {
                    return S_OK;
                }
                self.errors.status(E_INVALIDARG, array, index);
                failure
            }
            Entry::Signal { fence, value } => {
                let result = fence
                    .as_ref()
                    .map_or(E_INVALIDARG, |fence| fence.signal(value));
                if result >= S_OK {
                    return S_OK;
                }
                let address = fence.as_ref().map_or(0, Fence::address);
                self.errors.signal(result, address, value);
                failure
            }
            Entry::Event(event) => {
                let result = event.map_or(E_INVALIDARG, |event| event.set());
                if result != S_OK {
                    self.errors.signal(result, 0, 0);
                }
                failure
            }
        }
    }
}

impl State {
    fn seek(&mut self) -> bool {
        self.cursor = self.cursor.max(self.front);
        let end = self.front + self.submitted as u64;
        while self.cursor < end {
            if self.entries[(self.cursor - self.front) as usize].is_waiting() {
                return true;
            }
            self.cursor += 1;
        }
        false
    }
}
