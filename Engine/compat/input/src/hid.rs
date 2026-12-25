use std::{
    collections::HashSet,
    io, ptr,
    sync::{Arc, Mutex, MutexGuard, PoisonError, Weak},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use windows_sys::{
    Win32::{
        Devices::{
            DeviceAndDriverInstallation::{
                CM_GET_DEVICE_INTERFACE_LIST_PRESENT, CM_Get_Device_Interface_List_SizeW,
                CM_Get_Device_Interface_ListW, CR_SUCCESS,
            },
            HumanInterfaceDevice::{
                HIDD_ATTRIBUTES, HIDP_CAPS, HIDP_STATUS_SUCCESS, HidD_FreePreparsedData,
                HidD_GetAttributes, HidD_GetHidGuid, HidD_GetPreparsedData, HidP_GetCaps,
            },
        },
        Foundation::{
            CloseHandle, ERROR_IO_PENDING, GENERIC_READ, GENERIC_WRITE, GetLastError, HANDLE,
            INVALID_HANDLE_VALUE, WAIT_OBJECT_0,
        },
        Storage::FileSystem::{
            CreateFileW, FILE_FLAG_OVERLAPPED, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
            ReadFile, WriteFile,
        },
        System::{
            IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED},
            Threading::{CreateEventW, SetEvent, WaitForMultipleObjects, WaitForSingleObject},
        },
    },
    core::GUID,
};

use crate::{abi::RumbleParams, host, hub::Hub, sony::Model};

pub(crate) const PADS: usize = 4;
const RESCAN: Duration = Duration::from_secs(1);
const RESEND: Duration = Duration::from_secs(2);
const WRITE_LIMIT_MILLISECONDS: u32 = 100;
const WIRED_REPORT_BYTES: usize = 64;
const MAX_REPORT_BYTES: usize = 4096;
const GAMEPAD_USAGE: (u16, u16) = (1, 5);

struct Owned(HANDLE);

unsafe impl Send for Owned {}
unsafe impl Sync for Owned {}

impl Owned {
    fn event() -> io::Result<Self> {
        let event = unsafe { CreateEventW(ptr::null(), 0, 0, ptr::null()) };
        if event.is_null() {
            Err(io::Error::last_os_error())
        } else {
            Ok(Self(event))
        }
    }

    fn signal(&self) {
        unsafe { SetEvent(self.0) };
    }
}

impl Drop for Owned {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

#[derive(Clone)]
pub(crate) struct Connection {
    pub(crate) path: Vec<u16>,
    pub(crate) model: Model,
    pub(crate) input_bytes: usize,
    pub(crate) output_bytes: usize,
}

#[derive(Default)]
struct Requests {
    connections: Vec<Connection>,
    rumble: [RumbleParams; PADS],
    stop: bool,
}

pub(crate) struct Link {
    requests: Mutex<Requests>,
    wake: Owned,
}

impl Link {
    pub(crate) fn new() -> io::Result<Self> {
        Ok(Self {
            requests: Mutex::default(),
            wake: Owned::event()?,
        })
    }

    fn lock(&self) -> MutexGuard<'_, Requests> {
        self.requests.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn publish(&self, rumble: [RumbleParams; PADS]) {
        let mut requests = self.lock();
        if requests.rumble != rumble {
            requests.rumble = rumble;
            self.wake.signal();
        }
    }

    pub(crate) fn connect(&self, connection: Connection) {
        self.lock().connections.push(connection);
        self.wake.signal();
    }

    pub(crate) fn stop(&self) {
        self.lock().stop = true;
        self.wake.signal();
    }
}

pub(crate) fn start(
    link: &Arc<Link>,
    hub: Weak<Hub>,
    discover: bool,
) -> io::Result<JoinHandle<()>> {
    let link = Arc::clone(link);
    thread::Builder::new()
        .name("sxng-input-hid".into())
        .spawn(move || {
            let mut monitor = Monitor {
                link,
                hub,
                pads: [const { None }; PADS],
                known: HashSet::new(),
            };
            monitor.run(discover);
        })
}

struct Monitor {
    link: Arc<Link>,
    hub: Weak<Hub>,
    pads: [Option<Pad>; PADS],
    known: HashSet<Vec<u16>>,
}

impl Monitor {
    fn run(&mut self, discover: bool) {
        let mut scan_at = Instant::now();
        loop {
            if discover && Instant::now() >= scan_at {
                self.scan();
                scan_at = Instant::now() + RESCAN;
            }
            let (connections, rumble, stop) = {
                let mut requests = self.link.lock();
                let connections = std::mem::take(&mut requests.connections);
                (connections, requests.rumble, requests.stop)
            };
            for (pad, target) in self.pads.iter_mut().zip(rumble) {
                if let Some(pad) = pad {
                    pad.apply(target);
                }
            }
            if stop {
                return;
            }
            for connection in &connections {
                self.open(connection);
            }
            self.wait();
        }
    }

    fn wait(&mut self) {
        let mut handles = vec![self.link.wake.0];
        let mut ports = Vec::new();
        for (port, pad) in self.pads.iter().enumerate() {
            if let Some(pad) = pad {
                handles.push(pad.read.event.0);
                ports.push(port);
            }
        }
        let signalled = unsafe {
            WaitForMultipleObjects(
                handles.len() as u32,
                handles.as_ptr(),
                0,
                RESCAN.as_millis() as u32,
            )
        };
        let first = signalled.wrapping_sub(WAIT_OBJECT_0) as usize;
        if !(1..handles.len()).contains(&first) {
            return;
        }
        for &port in &ports[first - 1..] {
            let ready = port == ports[first - 1]
                || self.pads[port].as_ref().is_some_and(|pad| {
                    let event = pad.read.event.0;
                    unsafe { WaitForSingleObject(event, 0) == WAIT_OBJECT_0 }
                });
            if ready {
                self.receive(port);
            }
        }
    }

    fn receive(&mut self, port: usize) {
        let Some(pad) = &mut self.pads[port] else {
            return;
        };
        let Some(length) = pad.read.finish(&pad.device) else {
            self.close(port);
            return;
        };
        let report = &pad.read.buffer[..length];
        let sample = pad.model.decode(report, pad.wireless);
        let restarted = pad.read.begin_read(&pad.device);
        if let Some(sample) = sample
            && let Some(hub) = self.hub.upgrade()
        {
            hub.attach_external(port, sample);
        }
        if !restarted {
            self.close(port);
        }
    }

    fn close(&mut self, port: usize) {
        if let Some(pad) = self.pads[port].take() {
            self.known.remove(&pad.path);
        }
        if let Some(hub) = self.hub.upgrade() {
            hub.attach_external(port, None);
        }
    }

    fn scan(&mut self) {
        let present = interfaces();
        self.known.retain(|path| present.contains(path));
        for path in present {
            if self.known.contains(&path) {
                continue;
            }
            match identify(&path) {
                Identity::Supported(connection) => self.open(&connection),
                Identity::Other => {
                    self.known.insert(path);
                }
                Identity::Unavailable => {}
            }
        }
    }

    fn open(&mut self, connection: &Connection) {
        let Some(free) = self.pads.iter().position(Option::is_none) else {
            return;
        };
        if let Some(pad) = Pad::open(connection) {
            self.known.insert(connection.path.clone());
            self.pads[free] = Some(pad);
        }
    }
}

struct Pad {
    path: Vec<u16>,
    device: Owned,
    model: Model,
    wireless: bool,
    writable: bool,
    output_bytes: usize,
    read: Transfer,
    write: Transfer,
    applied: RumbleParams,
    sent_at: Instant,
    sequence: u8,
}

impl Pad {
    fn open(connection: &Connection) -> Option<Self> {
        if !(1..=MAX_REPORT_BYTES).contains(&connection.input_bytes)
            || connection.output_bytes > MAX_REPORT_BYTES
        {
            return None;
        }
        let (device, writable) = match open_device(&connection.path, GENERIC_READ | GENERIC_WRITE) {
            Some(device) => (device, true),
            None => (open_device(&connection.path, GENERIC_READ)?, false),
        };
        let mut pad = Self {
            path: connection.path.clone(),
            device,
            model: connection.model,
            wireless: connection.input_bytes != WIRED_REPORT_BYTES,
            writable,
            output_bytes: connection.output_bytes,
            read: Transfer::new(connection.input_bytes)?,
            write: Transfer::new(connection.output_bytes)?,
            applied: RumbleParams::OFF,
            sent_at: Instant::now(),
            sequence: 0,
        };
        pad.read.begin_read(&pad.device).then_some(pad)
    }

    fn apply(&mut self, target: RumbleParams) {
        let refresh = target != RumbleParams::OFF && self.sent_at.elapsed() >= RESEND;
        if !self.writable || target == self.applied && !refresh {
            return;
        }
        let report = self.model.encode(target, self.wireless, self.sequence);
        self.sequence = (self.sequence + 1) & 0xf;
        self.sent_at = Instant::now();
        if report.len() <= self.output_bytes && self.write.send(&self.device, &report) {
            self.applied = target;
        }
    }
}

impl Drop for Pad {
    fn drop(&mut self) {
        self.read.cancel(&self.device);
        self.write.cancel(&self.device);
    }
}

struct Transfer {
    event: Owned,
    overlapped: Box<OVERLAPPED>,
    buffer: Box<[u8]>,
    pending: bool,
}

impl Transfer {
    fn new(length: usize) -> Option<Self> {
        let event = Owned::event().ok()?;
        let overlapped = Box::new(OVERLAPPED {
            hEvent: event.0,
            ..OVERLAPPED::default()
        });
        Some(Self {
            event,
            overlapped,
            buffer: vec![0; length].into(),
            pending: false,
        })
    }

    fn begin_read(&mut self, device: &Owned) -> bool {
        let started = unsafe {
            ReadFile(
                device.0,
                self.buffer.as_mut_ptr(),
                self.buffer.len() as u32,
                ptr::null_mut(),
                &mut *self.overlapped,
            )
        };
        self.pending = started != 0 || unsafe { GetLastError() } == ERROR_IO_PENDING;
        self.pending
    }

    fn send(&mut self, device: &Owned, report: &[u8]) -> bool {
        self.buffer.fill(0);
        self.buffer[..report.len()].copy_from_slice(report);
        let started = unsafe {
            WriteFile(
                device.0,
                self.buffer.as_ptr(),
                self.buffer.len() as u32,
                ptr::null_mut(),
                &mut *self.overlapped,
            )
        };
        self.pending = started != 0 || unsafe { GetLastError() } == ERROR_IO_PENDING;
        if !self.pending {
            return false;
        }
        if unsafe { WaitForSingleObject(self.event.0, WRITE_LIMIT_MILLISECONDS) } != WAIT_OBJECT_0 {
            self.cancel(device);
            return false;
        }
        self.finish(device).is_some()
    }

    fn finish(&mut self, device: &Owned) -> Option<usize> {
        let mut length = 0;
        let completed =
            unsafe { GetOverlappedResult(device.0, &*self.overlapped, &mut length, 1) != 0 };
        self.pending = false;
        (completed && length != 0).then_some(length as usize)
    }

    fn cancel(&mut self, device: &Owned) {
        if self.pending {
            unsafe { CancelIoEx(device.0, &*self.overlapped) };
            self.finish(device);
        }
    }
}

enum Identity {
    Supported(Connection),
    Other,
    Unavailable,
}

fn open_device(path: &[u16], access: u32) -> Option<Owned> {
    let device = unsafe {
        CreateFileW(
            path.as_ptr(),
            access,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_OVERLAPPED,
            ptr::null_mut(),
        )
    };
    (device != INVALID_HANDLE_VALUE).then_some(Owned(device))
}

fn identify(path: &[u16]) -> Identity {
    let Some(device) = open_device(path, 0) else {
        return Identity::Unavailable;
    };
    let mut attributes = HIDD_ATTRIBUTES {
        Size: size_of::<HIDD_ATTRIBUTES>() as u32,
        ..HIDD_ATTRIBUTES::default()
    };
    if !unsafe { HidD_GetAttributes(device.0, &mut attributes) } {
        return Identity::Unavailable;
    }
    let Some(model) = Model::find(attributes.VendorID, attributes.ProductID) else {
        return Identity::Other;
    };
    let mut parsed = 0;
    if !unsafe { HidD_GetPreparsedData(device.0, &mut parsed) } {
        return Identity::Unavailable;
    }
    let mut capabilities = HIDP_CAPS::default();
    let status = unsafe { HidP_GetCaps(parsed, &mut capabilities) };
    unsafe { HidD_FreePreparsedData(parsed) };
    if status != HIDP_STATUS_SUCCESS
        || (capabilities.UsagePage, capabilities.Usage) != GAMEPAD_USAGE
    {
        return Identity::Other;
    }
    Identity::Supported(Connection {
        path: path.to_vec(),
        model,
        input_bytes: capabilities.InputReportByteLength.into(),
        output_bytes: capabilities.OutputReportByteLength.into(),
    })
}

fn interfaces() -> Vec<Vec<u16>> {
    let mut class = GUID::from_u128(0);
    unsafe { HidD_GetHidGuid(&mut class) };
    let mut length = 0;
    let sized = unsafe {
        CM_Get_Device_Interface_List_SizeW(
            &mut length,
            &class,
            ptr::null(),
            CM_GET_DEVICE_INTERFACE_LIST_PRESENT,
        )
    };
    if sized != CR_SUCCESS || length == 0 {
        return Vec::new();
    }
    let mut list = vec![0; length as usize];
    let listed = unsafe {
        CM_Get_Device_Interface_ListW(
            &class,
            ptr::null(),
            list.as_mut_ptr(),
            length,
            CM_GET_DEVICE_INTERFACE_LIST_PRESENT,
        )
    };
    if listed != CR_SUCCESS {
        return Vec::new();
    }
    list.split(|unit| *unit == 0)
        .filter(|path| !path.is_empty())
        .map(|path| path.iter().copied().chain([0]).collect())
        .collect()
}

pub(crate) const fn port(pad: usize) -> usize {
    host::SLOTS + pad
}
