use std::{
    collections::VecDeque,
    ffi::c_void,
    ptr,
    sync::{Arc, Mutex, MutexGuard},
    time::Instant,
};

use windows_sys::Win32::Foundation::{
    E_FAIL, E_INVALIDARG, E_NOTIMPL, E_OUTOFMEMORY, E_POINTER, S_OK,
};

use crate::{memory::with_notification, runtime};

const FLOWGRAPH_COMPLETED: u32 = 0x02;
const COMMAND_COMPLETED: u32 = 0x10;
const DISCONNECTED: u32 = 0x80;
const FRAMES_PER_SECOND: u128 = 375;

#[repr(C)]
#[derive(Clone, Copy)]
struct Message {
    kind: u32,
    dropped: u32,
    timestamp_us: u32,
    payload: [u8; 16],
}

#[repr(C)]
struct Interface {
    methods: &'static Methods,
}

#[repr(C)]
struct Methods {
    connect: extern "system" fn(*mut Interface, u32, u32) -> i32,
    disconnect: extern "system" fn(*mut Interface) -> i32,
    submit: unsafe extern "system" fn(*mut Interface, u32, u64, u32, *const c_void, u32) -> i32,
    pop: unsafe extern "system" fn(*mut Interface, *mut Message) -> bool,
    count: extern "system" fn(*mut Interface) -> u32,
    release: extern "system" fn(*mut Interface),
    reserved: [extern "system" fn(*mut Interface) -> i32; 8],
}

static METHODS: Methods = Methods {
    connect,
    disconnect,
    submit,
    pop,
    count,
    release,
    reserved: [unsupported; 8],
};

struct Connection {
    active: bool,
    retired: bool,
    subscribed: u32,
    message_limit: usize,
    messages: VecDeque<Message>,
    lost: u32,
    epoch: Instant,
}

impl Connection {
    fn new() -> Self {
        Self {
            active: false,
            retired: false,
            subscribed: 0,
            message_limit: 0,
            messages: VecDeque::new(),
            lost: 0,
            epoch: Instant::now(),
        }
    }

    fn start(&mut self, commands: u32, messages: u32) -> i32 {
        if commands == 0 {
            return E_INVALIDARG;
        }
        if self.retired || self.active {
            return E_FAIL;
        }
        let mut queue = VecDeque::new();
        if queue.try_reserve_exact(messages as usize).is_err() {
            return E_OUTOFMEMORY;
        }
        self.active = true;
        self.subscribed = 0;
        self.message_limit = messages as usize;
        self.messages = queue;
        self.lost = 0;
        self.epoch = Instant::now();
        S_OK
    }

    fn frame(&self) -> u32 {
        (self.epoch.elapsed().as_nanos() * FRAMES_PER_SECOND / 1_000_000_000) as u32
    }

    fn publish(&mut self, kind: u32, payload: [u8; 16]) {
        if self.subscribed & kind == 0 {
            return;
        }
        if self.messages.len() == self.message_limit {
            self.lost = self.lost.saturating_add(1);
            return;
        }
        self.messages.push_back(Message {
            kind,
            dropped: std::mem::take(&mut self.lost),
            timestamp_us: self.epoch.elapsed().as_micros() as u32,
            payload,
        });
    }

    fn apply(&mut self, command: Command, number: u32, id: u64) -> i32 {
        if !self.active || self.retired {
            return E_FAIL;
        }
        match command {
            Command::Subscribe(mask) => self.subscribed |= mask,
            Command::Unsubscribe(mask) => self.subscribed &= !mask,
            Command::RegisterGraph(graph) => {
                let mut payload = [0; 16];
                payload[..4].copy_from_slice(&graph.to_le_bytes());
                self.publish(FLOWGRAPH_COMPLETED, payload);
            }
        }
        self.finish_command(number, id);
        S_OK
    }

    fn finish_command(&mut self, number: u32, id: u64) {
        if id != 0 {
            let mut payload = [0; 16];
            payload[..4].copy_from_slice(&number.to_le_bytes());
            payload[4..12].copy_from_slice(&id.to_le_bytes());
            payload[12..].copy_from_slice(&self.frame().to_le_bytes());
            self.publish(COMMAND_COMPLETED, payload);
        }
    }

    fn stop(&mut self) -> i32 {
        if !self.active || self.retired {
            return E_FAIL;
        }
        self.publish(DISCONNECTED, [0; 16]);
        self.active = false;
        S_OK
    }
}

enum Command {
    RegisterGraph(u32),
    Subscribe(u32),
    Unsubscribe(u32),
}

impl Command {
    unsafe fn parse(number: u32, data: *const c_void) -> Result<Self, i32> {
        if !matches!(number, 1..=3) {
            return Err(E_NOTIMPL);
        }
        if data.is_null() {
            return Err(E_POINTER);
        }
        let words = data.cast::<u32>();
        Ok(match number {
            1 => Self::RegisterGraph(unsafe { words.add(1).read_unaligned() }),
            2 => Self::Subscribe(unsafe { words.read_unaligned() }),
            3 => Self::Unsubscribe(unsafe { words.read_unaligned() }),
            _ => unreachable!(),
        })
    }
}

struct Entry {
    address: usize,
    connection: Arc<Control>,
}

struct Control {
    commands: Mutex<()>,
    state: Mutex<Connection>,
}

static INTERFACES: Mutex<Vec<Entry>> = Mutex::new(Vec::new());

fn registry() -> MutexGuard<'static, Vec<Entry>> {
    INTERFACES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn lookup(interface: *mut Interface) -> Option<Arc<Control>> {
    registry()
        .iter()
        .find(|entry| entry.address == interface as usize)
        .map(|entry| entry.connection.clone())
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

extern "system" fn connect(interface: *mut Interface, commands: u32, messages: u32) -> i32 {
    let Some(connection) = lookup(interface) else {
        return E_INVALIDARG;
    };
    let _command = lock(&connection.commands);
    lock(&connection.state).start(commands, messages)
}

extern "system" fn disconnect(interface: *mut Interface) -> i32 {
    let Some(connection) = lookup(interface) else {
        return E_INVALIDARG;
    };
    let _command = lock(&connection.commands);
    lock(&connection.state).stop()
}

unsafe extern "system" fn submit(
    interface: *mut Interface,
    number: u32,
    id: u64,
    _: u32,
    data: *const c_void,
    notification: u32,
) -> i32 {
    let Some(connection) = lookup(interface) else {
        return E_INVALIDARG;
    };
    let _command = lock(&connection.commands);
    {
        let state = lock(&connection.state);
        if !state.active || state.retired {
            return E_FAIL;
        }
    }
    if runtime::handles(number) {
        return with_notification(notification, || {
            let result = unsafe { runtime::command(number, data) };
            if result == S_OK {
                lock(&connection.state).finish_command(number, id);
            }
            result
        });
    }
    let command = match unsafe { Command::parse(number, data) } {
        Ok(command) => command,
        Err(error) => return error,
    };
    with_notification(notification, || {
        lock(&connection.state).apply(command, number, id)
    })
}

unsafe extern "system" fn pop(interface: *mut Interface, out: *mut Message) -> bool {
    if out.is_null() {
        return false;
    }
    let Some(connection) = lookup(interface) else {
        return false;
    };
    let mut state = lock(&connection.state);
    let Some(message) = state.messages.pop_front() else {
        return false;
    };
    unsafe { out.write_unaligned(message) };
    true
}

extern "system" fn count(interface: *mut Interface) -> u32 {
    lookup(interface).map_or(0, |connection| {
        lock(&connection.state).messages.len() as u32
    })
}

extern "system" fn release(interface: *mut Interface) {
    let entry = {
        let mut entries = registry();
        let Some(index) = entries
            .iter()
            .position(|entry| entry.address == interface as usize)
        else {
            return;
        };
        entries.swap_remove(index)
    };
    {
        let _command = lock(&entry.connection.commands);
        let mut state = lock(&entry.connection.state);
        state.retired = true;
        state.active = false;
        state.messages.clear();
    }
    unsafe { drop(Box::from_raw(interface)) };
}

extern "system" fn unsupported(_: *mut Interface) -> i32 {
    E_NOTIMPL
}

#[unsafe(export_name = "AcpHalCreate")]
unsafe extern "system" fn create(out: *mut *mut Interface) -> i32 {
    if out.is_null() {
        return E_POINTER;
    }
    unsafe { out.write(ptr::null_mut()) };
    let mut entries = registry();
    if entries.try_reserve(1).is_err() {
        return E_OUTOFMEMORY;
    }
    let interface = Box::into_raw(Box::new(Interface { methods: &METHODS }));
    entries.push(Entry {
        address: interface as usize,
        connection: Arc::new(Control {
            commands: Mutex::new(()),
            state: Mutex::new(Connection::new()),
        }),
    });
    unsafe { out.write(interface) };
    S_OK
}
