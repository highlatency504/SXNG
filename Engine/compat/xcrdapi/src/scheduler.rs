use std::{
    collections::VecDeque,
    ptr,
    sync::{Arc, Condvar, Mutex},
    thread,
};

use windows_sys::Win32::{
    Foundation::E_OUTOFMEMORY,
    System::LibraryLoader::{
        GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_PIN, GetModuleHandleExW,
    },
};

use super::{
    lock,
    metrics::Priority,
    queue::{Job, QueueCore},
    transfer::Worker,
    wait,
};

const MIN_WORKERS: usize = 6;
const MAX_WORKERS: usize = 9;
const LEVELS: usize = 4;

const CHARGE_PER_BYTE: [u64; LEVELS] = [100, 10, 1, 1];
const MIN_CHARGED_BYTES: u64 = 4 << 10;

static SCHEDULER: Scheduler = Scheduler {
    state: Mutex::new(State {
        ready: [const { VecDeque::new() }; LEVELS],
        spent: [0; LEVELS],
        floor: 0,
        workers: 0,
        bulk_running: 0,
    }),
    work: Condvar::new(),
};

struct Scheduler {
    state: Mutex<State>,
    work: Condvar,
}

struct State {
    ready: [VecDeque<Arc<QueueCore>>; LEVELS],
    spent: [u64; LEVELS],
    floor: u64,
    workers: usize,
    bulk_running: usize,
}

pub(super) fn announce(queue: &Arc<QueueCore>) {
    let mut state = lock(&SCHEDULER.state);
    if state.workers == 0 {
        state.workers = start_workers();
    }
    state.insert(queue);
    let unattended = state.workers == 0;
    drop(state);
    if unattended {
        drain();
    } else {
        SCHEDULER.work.notify_all();
    }
}

fn start_workers() -> usize {
    if !pin_module() {
        return 0;
    }
    let wanted = thread::available_parallelism()
        .map_or(MIN_WORKERS, |count| count.get().div_ceil(2))
        .clamp(MIN_WORKERS, MAX_WORKERS);
    (0..wanted)
        .filter_map(|index| {
            let worker = Worker::new().ok()?;
            thread::Builder::new()
                .name(format!("storage-{index}"))
                .spawn(move || run(worker))
                .ok()
        })
        .count()
}

fn pin_module() -> bool {
    let mut module = ptr::null_mut();
    let address = (&raw const SCHEDULER).cast();
    unsafe {
        GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_PIN,
            address,
            &raw mut module,
        ) != 0
    }
}

fn run(mut worker: Worker) {
    let mut state = lock(&SCHEDULER.state);
    loop {
        let Some((queue, job)) = state.take() else {
            state = wait(&SCHEDULER.work, state);
            continue;
        };
        drop(state);
        let bulk = is_bulk(queue.priority);
        execute(&mut worker, &queue, job);
        state = lock(&SCHEDULER.state);
        if bulk {
            state.bulk_running -= 1;
            SCHEDULER.work.notify_one();
        }
    }
}

fn drain() {
    let mut worker = Worker::new().ok();
    loop {
        let Some((queue, job)) = lock(&SCHEDULER.state).take() else {
            return;
        };
        match &mut worker {
            Some(worker) => execute(worker, &queue, job),
            None => queue.complete(job, E_OUTOFMEMORY),
        }
        if is_bulk(queue.priority) {
            lock(&SCHEDULER.state).bulk_running -= 1;
        }
    }
}

fn execute(worker: &mut Worker, queue: &QueueCore, job: Job) {
    let pending = queue.hold_pending();
    let result = worker.execute(&job.request, job.file.as_ref());
    drop(pending);
    queue.complete(job, result);
}

fn is_bulk(priority: Priority) -> bool {
    priority != Priority::Realtime
}

impl State {
    fn insert(&mut self, queue: &Arc<QueueCore>) {
        let level = queue.priority as usize;
        let ready = &mut self.ready[level];
        if ready.is_empty() {
            self.spent[level] = self.spent[level].max(self.floor);
        }
        if !ready.iter().any(|listed| Arc::ptr_eq(listed, queue)) {
            ready.push_back(Arc::clone(queue));
        }
    }

    fn take(&mut self) -> Option<(Arc<QueueCore>, Job)> {
        let bulk_available = self.bulk_running < self.workers.saturating_sub(1).max(1);
        loop {
            let level = (0..LEVELS)
                .rev()
                .filter(|&level| bulk_available || level == Priority::Realtime as usize)
                .filter(|&level| !self.ready[level].is_empty())
                .min_by_key(|&level| self.spent[level])?;
            let queue = self.ready[level].pop_front()?;
            let (job, more) = queue.next();
            if more {
                self.ready[level].push_back(Arc::clone(&queue));
            }
            let Some(job) = job else {
                continue;
            };
            let bytes = u64::from(job.request.source_size).max(MIN_CHARGED_BYTES);
            self.floor = self.spent[level];
            self.spent[level] += bytes * CHARGE_PER_BYTE[level];
            self.bulk_running += usize::from(is_bulk(queue.priority));
            return Some((queue, job));
        }
    }
}
