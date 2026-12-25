use std::{
    ffi::c_void,
    sync::{
        Arc, Condvar, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::Duration,
};

use windows_sys::Win32::Foundation::{
    E_FAIL, E_INVALIDARG, E_NOTIMPL, E_OUTOFMEMORY, E_POINTER, S_OK,
};

use crate::{
    memory::MemoryView,
    xma::{DecoderError, XmaEngine, XmaError},
    xma_codec::CodecProvider,
};

const ACTIVE_INTERVAL: Duration = Duration::from_millis(2);

struct Service {
    engine: Mutex<XmaEngine>,
    codec: Result<CodecProvider, DecoderError>,
    count: u32,
    stopping: AtomicBool,
    pending: Mutex<bool>,
    wake: Condvar,
}

impl Service {
    fn notify(&self) {
        *lock(&self.pending) = true;
        self.wake.notify_one();
    }

    fn wait(&self, active: bool) -> bool {
        let pending = lock(&self.pending);
        let mut pending = if active {
            self.wake
                .wait_timeout_while(pending, ACTIVE_INTERVAL, |pending| {
                    !*pending && !self.stopping.load(Ordering::Acquire)
                })
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .0
        } else {
            self.wake
                .wait_while(pending, |pending| {
                    !*pending && !self.stopping.load(Ordering::Acquire)
                })
                .unwrap_or_else(std::sync::PoisonError::into_inner)
        };
        *pending = false;
        !self.stopping.load(Ordering::Acquire)
    }
}

struct Runtime {
    service: Arc<Service>,
    worker: JoinHandle<()>,
}

static RUNTIME: Mutex<Option<Runtime>> = Mutex::new(None);

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn worker(service: Arc<Service>) {
    let mut memory = MemoryView;
    let mut active = false;
    let block_budget = (service.count as usize).saturating_mul(2).clamp(8, 512);
    while service.wait(active) {
        let mut engine = lock(&service.engine);
        if service.stopping.load(Ordering::Acquire) {
            break;
        }
        let mut create = |format| match &service.codec {
            Ok(provider) => provider.create_decoder(format),
            Err(error) => Err(*error),
        };
        let progress = engine.pump(&mut memory, &mut create, block_budget);
        active = progress
            .as_ref()
            .map_or_else(|_| engine.has_active_contexts(), |stats| stats.active != 0);
        drop(engine);
        if active && progress.is_ok_and(|stats| stats.blocks_written >= block_budget) {
            service.notify();
        }
    }
}

pub(crate) fn start(base: u32, count: u32) -> i32 {
    if count == 0 {
        return S_OK;
    }
    let mut runtime = lock(&RUNTIME);
    if runtime.is_some() {
        return E_FAIL;
    }
    let engine = match XmaEngine::new(base, count) {
        Ok(engine) => engine,
        Err(error) => return translate_error(error),
    };
    let service = Arc::new(Service {
        engine: Mutex::new(engine),
        codec: CodecProvider::load(),
        count,
        stopping: AtomicBool::new(false),
        pending: Mutex::new(false),
        wake: Condvar::new(),
    });
    let worker_service = Arc::clone(&service);
    let Ok(worker) = thread::Builder::new()
        .name("sxng-xma".into())
        .spawn(move || worker(worker_service))
    else {
        return E_OUTOFMEMORY;
    };
    *runtime = Some(Runtime { service, worker });
    S_OK
}

pub(crate) fn stop() {
    let Some(runtime) = lock(&RUNTIME).take() else {
        return;
    };
    runtime.service.stopping.store(true, Ordering::Release);
    runtime.service.notify();
    let _ = runtime.worker.join();
    drop(lock(&runtime.service.engine));
}

pub(crate) fn handles(number: u32) -> bool {
    matches!(number, 5..=8 | 18)
}

fn translate_error(error: XmaError) -> i32 {
    match error {
        XmaError::ResourceLimit => E_OUTOFMEMORY,
        XmaError::UnsupportedSeek
        | XmaError::UnsupportedLoop
        | XmaError::Decoder(DecoderError::Unavailable) => E_NOTIMPL,
        XmaError::InvalidCommand | XmaError::InvalidContext | XmaError::Memory => E_INVALIDARG,
        _ => E_FAIL,
    }
}

pub(crate) unsafe fn command(number: u32, data: *const c_void) -> i32 {
    if !handles(number) {
        return E_NOTIMPL;
    }
    let service = {
        let runtime = lock(&RUNTIME);
        let Some(runtime) = runtime.as_ref() else {
            return E_FAIL;
        };
        Arc::clone(&runtime.service)
    };
    if data.is_null() {
        return E_POINTER;
    }
    if matches!(number, 5 | 6)
        && let Err(error) = &service.codec
    {
        return translate_error(XmaError::Decoder(*error));
    }
    let word_count = match number {
        5 | 7 => 1,
        6 | 8 => service.count.div_ceil(32) as usize,
        18 => 2,
        _ => unreachable!(),
    };
    let mut short = [0; 2];
    let mut long = Vec::new();
    let words = if word_count <= short.len() {
        &mut short[..word_count]
    } else {
        if long.try_reserve_exact(word_count).is_err() {
            return E_OUTOFMEMORY;
        }
        long.resize(word_count, 0);
        long.as_mut_slice()
    };
    let input = data.cast::<u32>();
    for (index, word) in words.iter_mut().enumerate() {
        *word = unsafe { input.add(index).read_unaligned() };
    }
    let result = {
        let mut engine = lock(&service.engine);
        if service.stopping.load(Ordering::Acquire) {
            return E_FAIL;
        }
        engine.command(&mut MemoryView, number, words)
    };
    match result {
        Ok(true) => {
            service.notify();
            S_OK
        }
        Ok(false) => E_NOTIMPL,
        Err(error) => translate_error(error),
    }
}
