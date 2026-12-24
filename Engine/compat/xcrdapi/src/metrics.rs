use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::Relaxed};

use super::abi::{PriorityStats, Stats};

#[repr(usize)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Priority {
    Low = 0,
    Normal = 1,
    High = 2,
    Realtime = 3,
}

impl Priority {
    pub(super) const fn from_abi(value: i8) -> Option<Self> {
        match value {
            -1 => Some(Self::Low),
            0 => Some(Self::Normal),
            1 => Some(Self::High),
            2 => Some(Self::Realtime),
            _ => None,
        }
    }
}

pub(super) struct Gauge {
    current: AtomicU32,
    peak: AtomicU32,
}

impl Gauge {
    const fn new() -> Self {
        Self {
            current: AtomicU32::new(0),
            peak: AtomicU32::new(0),
        }
    }

    pub(super) fn hold(&'static self, amount: u32) -> Held {
        let previous = self.current.fetch_add(amount, Relaxed);
        self.peak
            .fetch_max(previous.saturating_add(amount), Relaxed);
        Held {
            gauge: self,
            amount,
        }
    }

    fn read(&self) -> (u32, u32) {
        let current = self.current.load(Relaxed);
        (current, self.peak.load(Relaxed).max(current))
    }
}

pub(super) struct Held {
    gauge: &'static Gauge,
    amount: u32,
}

impl Drop for Held {
    fn drop(&mut self) {
        self.gauge.current.fetch_sub(self.amount, Relaxed);
    }
}

pub(super) struct QueueMetrics {
    pub queues: Gauge,
    pub opened: AtomicU32,
    pub statuses: AtomicU32,
    pub fences: AtomicU32,
    pub pending: Gauge,
    pub requests: AtomicU32,
    pub source_bytes: AtomicU64,
    pub destination_bytes: AtomicU64,
}

impl QueueMetrics {
    const fn new() -> Self {
        Self {
            queues: Gauge::new(),
            opened: AtomicU32::new(0),
            statuses: AtomicU32::new(0),
            fences: AtomicU32::new(0),
            pending: Gauge::new(),
            requests: AtomicU32::new(0),
            source_bytes: AtomicU64::new(0),
            destination_bytes: AtomicU64::new(0),
        }
    }

    fn snapshot(&self) -> PriorityStats {
        let (current_queues, max_queues) = self.queues.read();
        PriorityStats {
            current_queues,
            max_queues,
            cumulative_queues: self.opened.load(Relaxed),
            total_statuses: self.statuses.load(Relaxed),
            total_fences: self.fences.load(Relaxed),
            pending_requests: self.pending.read().0,
            total_requests: self.requests.load(Relaxed),
            reserved: 0,
            total_source_bytes: self.source_bytes.load(Relaxed),
            total_destination_bytes: self.destination_bytes.load(Relaxed),
        }
    }
}

pub(super) struct Metrics {
    pub priorities: [QueueMetrics; 4],
    pub storage: Gauge,
    pub storage_requests: AtomicU32,
    pub storage_retries: AtomicU32,
    pub storage_errors: AtomicU32,
    pub decompressions: Gauge,
    pub decompression_requests: AtomicU32,
    pub decompression_errors: AtomicU32,
    pub staging_stalls: AtomicU32,
    pub files: Gauge,
    pub opened_files: AtomicU32,
    pub memory: Gauge,
    pub errors: AtomicU32,
}

pub(super) static METRICS: Metrics = Metrics {
    priorities: [const { QueueMetrics::new() }; 4],
    storage: Gauge::new(),
    storage_requests: AtomicU32::new(0),
    storage_retries: AtomicU32::new(0),
    storage_errors: AtomicU32::new(0),
    decompressions: Gauge::new(),
    decompression_requests: AtomicU32::new(0),
    decompression_errors: AtomicU32::new(0),
    staging_stalls: AtomicU32::new(0),
    files: Gauge::new(),
    opened_files: AtomicU32::new(0),
    memory: Gauge::new(),
    errors: AtomicU32::new(0),
};

pub(super) fn count(counter: &AtomicU32) {
    counter.fetch_add(1, Relaxed);
}

impl Metrics {
    pub(super) fn queue(&'static self, priority: Priority) -> &'static QueueMetrics {
        &self.priorities[priority as usize]
    }

    pub(super) fn snapshot(&self) -> Stats {
        let (current_open_files, max_open_files) = self.files.read();
        let (current_memory_bytes, max_memory_bytes) = self.memory.read();
        Stats {
            priorities: std::array::from_fn(|index| self.priorities[index].snapshot()),
            pending_storage_requests: self.storage.read().0,
            total_storage_requests: self.storage_requests.load(Relaxed),
            storage_retries: self.storage_retries.load(Relaxed),
            storage_errors: self.storage_errors.load(Relaxed),
            pending_decompressions: self.decompressions.read().0,
            total_decompressions: self.decompression_requests.load(Relaxed),
            decompression_errors: self.decompression_errors.load(Relaxed),
            staging_stalls: self.staging_stalls.load(Relaxed),
            current_open_files,
            max_open_files,
            cumulative_open_files: self.opened_files.load(Relaxed),
            current_memory_bytes,
            max_memory_bytes,
            errors: self.errors.load(Relaxed),
            ..Stats::default()
        }
    }
}
