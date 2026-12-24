use std::{
    collections::VecDeque,
    ffi::c_void,
    sync::{
        Arc, Mutex, MutexGuard, OnceLock,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    thread::{self, JoinHandle},
};

use windows::{
    Win32::{
        Foundation::{
            E_FAIL, ERROR_BUSY, ERROR_CLASS_ALREADY_EXISTS, GetLastError, HINSTANCE, HMODULE, HWND,
            LPARAM, LRESULT, RECT, WPARAM,
        },
        Graphics::Gdi::ValidateRect,
        System::{
            LibraryLoader::{
                GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
                GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, GetModuleHandleExW,
            },
            Threading::GetCurrentThreadId,
        },
        UI::WindowsAndMessaging::{
            AdjustWindowRectEx, CREATESTRUCTW, CW_USEDEFAULT, CreateWindowExW, DefWindowProcW,
            DestroyWindow, DispatchMessageW, GWLP_USERDATA, GetClientRect, GetMessageW,
            GetWindowLongPtrW, IDC_ARROW, IsWindow, LoadCursorW, MSG, PostQuitMessage,
            PostThreadMessageW, RegisterClassExW, SIZE_MAXIMIZED, SIZE_MINIMIZED, SIZE_RESTORED,
            SW_SHOWNORMAL, SetWindowLongPtrW, ShowWindow, TranslateMessage, UnregisterClassW,
            WINDOW_EX_STYLE, WM_APP, WM_CLOSE, WM_DESTROY, WM_ERASEBKGND, WM_NCCREATE,
            WM_NCDESTROY, WM_PAINT, WM_SIZE, WNDCLASSEXW, WS_OVERLAPPEDWINDOW,
        },
    },
    core::{HRESULT, PCWSTR, w},
};

use super::diagnostic::{Failure, Phase};

const CLASS_NAME: PCWSTR = w!("SxngPresentationWindow");
const DEFAULT_TITLE: PCWSTR = w!("SXNG");
const DESTROY_REQUEST: u32 = WM_APP + 1;
const EVENT_CAPACITY: usize = 256;

pub const DEFAULT_WIDTH: u32 = 1280;
pub const DEFAULT_HEIGHT: u32 = 720;
pub const MAX_EXTENT: u32 = 16_384;

#[repr(u32)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum EventKind {
    Resized = 1,
    Minimized = 2,
    Restored = 3,
    CloseRequested = 4,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct WindowEvent {
    pub kind: u32,
    pub width: u32,
    pub height: u32,
    pub reserved: u32,
    pub sequence: u64,
}

const _: () = assert!(size_of::<WindowEvent>() == 24);

#[derive(Clone, Copy, Default)]
pub struct Extent {
    pub width: u32,
    pub height: u32,
    pub minimized: bool,
}

#[derive(Default)]
struct State {
    extent: Extent,
    events: VecDeque<WindowEvent>,
    sequence: u64,
}

impl State {
    fn push(&mut self, kind: EventKind, width: u32, height: u32) {
        self.sequence += 1;
        let event = WindowEvent {
            kind: kind as u32,
            width,
            height,
            reserved: 0,
            sequence: self.sequence,
        };
        if kind == EventKind::Resized
            && let Some(last) = self.events.back_mut()
            && last.kind == EventKind::Resized as u32
        {
            *last = event;
            return;
        }
        if self.events.len() == EVENT_CAPACITY {
            self.events.pop_front();
        }
        self.events.push_back(event);
    }
}

#[derive(Default)]
pub struct Shared {
    state: Mutex<State>,
    presenters: AtomicUsize,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|error| error.into_inner())
    }

    pub fn extent(&self) -> Extent {
        self.lock().extent
    }

    pub fn poll(&self) -> Option<WindowEvent> {
        self.lock().events.pop_front()
    }

    fn sized(&self, kind: u32, width: u32, height: u32) {
        let mut state = self.lock();
        if kind == SIZE_MINIMIZED {
            if !state.extent.minimized {
                state.extent.minimized = true;
                let Extent { width, height, .. } = state.extent;
                state.push(EventKind::Minimized, width, height);
            }
            return;
        }
        if kind != SIZE_RESTORED && kind != SIZE_MAXIMIZED {
            return;
        }
        if state.extent.minimized {
            state.extent.minimized = false;
            state.push(EventKind::Restored, width, height);
        }
        if (width, height) != (state.extent.width, state.extent.height) {
            state.extent.width = width;
            state.extent.height = height;
            state.push(EventKind::Resized, width, height);
        }
    }

    fn close_requested(&self) {
        let mut state = self.lock();
        let Extent { width, height, .. } = state.extent;
        state.push(EventKind::CloseRequested, width, height);
    }
}

pub struct Attachment(Arc<Shared>);

impl Attachment {
    pub fn shared(&self) -> &Shared {
        &self.0
    }
}

impl Drop for Attachment {
    fn drop(&mut self) {
        self.0.presenters.fetch_sub(1, Ordering::AcqRel);
    }
}

pub struct Window {
    hwnd: isize,
    thread_id: u32,
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

pub struct Options {
    pub width: u32,
    pub height: u32,
    pub visible: bool,
    pub title: Vec<u16>,
}

impl Window {
    pub fn create(options: Options) -> Result<Self, Failure> {
        let shared = Arc::new(Shared::default());
        let (sender, receiver) = mpsc::channel();
        let owned = shared.clone();
        let thread = thread::Builder::new()
            .name("sxng-presentation-window".into())
            .spawn(move || run(owned, options, sender))
            .map_err(|_| Failure::new(Phase::Window, E_FAIL))?;
        match receiver.recv() {
            Ok(Ok((hwnd, thread_id))) => Ok(Self {
                hwnd,
                thread_id,
                shared,
                thread: Some(thread),
            }),
            Ok(Err(code)) => {
                let _ = thread.join();
                Err(Failure::new(Phase::Window, code))
            }
            Err(_) => {
                let _ = thread.join();
                Err(Failure::new(Phase::Window, E_FAIL))
            }
        }
    }

    pub fn hwnd(&self) -> HWND {
        HWND(self.hwnd as *mut c_void)
    }

    pub fn shared(&self) -> &Shared {
        &self.shared
    }

    pub fn attach(&self) -> Attachment {
        self.shared.presenters.fetch_add(1, Ordering::AcqRel);
        Attachment(self.shared.clone())
    }

    pub fn close(&mut self) -> Result<(), Failure> {
        if self.shared.presenters.load(Ordering::Acquire) != 0 {
            return Err(Failure::new(Phase::State, ERROR_BUSY.to_hresult()));
        }
        self.stop();
        Ok(())
    }

    fn stop(&mut self) {
        if let Some(thread) = self.thread.take() {
            let _ = unsafe {
                PostThreadMessageW(self.thread_id, DESTROY_REQUEST, WPARAM(0), LPARAM(0))
            };
            let _ = thread.join();
        }
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        self.stop();
    }
}

type Ready = mpsc::Sender<Result<(isize, u32), HRESULT>>;

fn run(shared: Arc<Shared>, options: Options, ready: Ready) {
    let hwnd = match unsafe { open(&shared, &options) } {
        Ok(hwnd) => hwnd,
        Err(code) => {
            let _ = ready.send(Err(code));
            return;
        }
    };
    if ready
        .send(Ok((hwnd.0 as isize, unsafe { GetCurrentThreadId() })))
        .is_err()
    {
        let _ = unsafe { DestroyWindow(hwnd) };
    }
    let mut message = MSG::default();
    while unsafe { GetMessageW(&mut message, None, 0, 0) }.0 > 0 {
        if message.hwnd.is_invalid() && message.message == DESTROY_REQUEST {
            let _ = unsafe { DestroyWindow(hwnd) };
            continue;
        }
        unsafe {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
    if unsafe { IsWindow(Some(hwnd)) }.as_bool() {
        let _ = unsafe { DestroyWindow(hwnd) };
    }
}

fn module() -> HINSTANCE {
    let mut handle = HMODULE::default();
    let anchor = PCWSTR(module as fn() -> HINSTANCE as *const u16);
    let flags =
        GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT;
    let _ = unsafe { GetModuleHandleExW(flags, anchor, &mut handle) };
    handle.into()
}

fn register(instance: HINSTANCE) -> Result<(), HRESULT> {
    static CLASS: OnceLock<Result<(), HRESULT>> = OnceLock::new();
    *CLASS.get_or_init(|| {
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(procedure),
            hInstance: instance,
            hCursor: unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default(),
            lpszClassName: CLASS_NAME,
            ..Default::default()
        };
        if unsafe { RegisterClassExW(&class) } != 0 {
            return Ok(());
        }
        let error = unsafe { GetLastError() };
        if error != ERROR_CLASS_ALREADY_EXISTS {
            return Err(error.to_hresult());
        }
        unsafe { UnregisterClassW(CLASS_NAME, Some(instance)) }.map_err(|error| error.code())?;
        match unsafe { RegisterClassExW(&class) } {
            0 => Err(unsafe { GetLastError() }.to_hresult()),
            _ => Ok(()),
        }
    })
}

unsafe fn open(shared: &Arc<Shared>, options: &Options) -> Result<HWND, HRESULT> {
    let instance = module();
    register(instance)?;
    let mut frame = RECT {
        left: 0,
        top: 0,
        right: options.width as i32,
        bottom: options.height as i32,
    };
    let style = WS_OVERLAPPEDWINDOW;
    unsafe { AdjustWindowRectEx(&mut frame, style, false, WINDOW_EX_STYLE(0)) }
        .map_err(|error| error.code())?;
    let title = if options.title.is_empty() {
        DEFAULT_TITLE
    } else {
        PCWSTR(options.title.as_ptr())
    };
    let hwnd = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            CLASS_NAME,
            title,
            style,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            frame.right - frame.left,
            frame.bottom - frame.top,
            None,
            None,
            Some(instance),
            Some(Arc::as_ptr(shared).cast()),
        )
    }
    .map_err(|error| error.code())?;
    let mut client = RECT::default();
    if let Err(error) = unsafe { GetClientRect(hwnd, &mut client) } {
        let _ = unsafe { DestroyWindow(hwnd) };
        return Err(error.code());
    }
    {
        let mut state = shared.lock();
        state.extent = Extent {
            width: (client.right - client.left).max(0) as u32,
            height: (client.bottom - client.top).max(0) as u32,
            minimized: false,
        };
        state.events.clear();
    }
    if options.visible {
        let _ = unsafe { ShowWindow(hwnd, SW_SHOWNORMAL) };
    }
    Ok(hwnd)
}

unsafe extern "system" fn procedure(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if message == WM_NCCREATE {
        let create = unsafe { &*(lparam.0 as *const CREATESTRUCTW) };
        unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.lpCreateParams as isize) };
        return unsafe { DefWindowProcW(hwnd, message, wparam, lparam) };
    }
    let shared = unsafe { (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Shared).as_ref() };
    match (message, shared) {
        (WM_SIZE, Some(shared)) => {
            let width = (lparam.0 as usize & 0xffff) as u32;
            let height = ((lparam.0 as usize >> 16) & 0xffff) as u32;
            shared.sized(wparam.0 as u32, width, height);
            LRESULT(0)
        }
        (WM_CLOSE, Some(shared)) => {
            shared.close_requested();
            LRESULT(0)
        }
        (WM_PAINT, _) => {
            let _ = unsafe { ValidateRect(Some(hwnd), None) };
            LRESULT(0)
        }
        (WM_ERASEBKGND, _) => LRESULT(1),
        (WM_DESTROY, _) => {
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        (WM_NCDESTROY, _) => {
            unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) };
            unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
        }
        _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
}
