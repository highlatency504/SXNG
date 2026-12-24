use windows::{
    Win32::{
        Foundation::S_OK,
        Graphics::Dxgi::{
            DXGI_ERROR_DEVICE_HUNG, DXGI_ERROR_DEVICE_REMOVED, DXGI_ERROR_DEVICE_RESET,
            DXGI_ERROR_DRIVER_INTERNAL_ERROR,
        },
    },
    core::HRESULT,
};

#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Config = 1,
    Window = 2,
    Factory = 3,
    SwapChain = 4,
    Buffers = 5,
    Source = 6,
    Frame = 7,
    Record = 8,
    Submit = 9,
    Present = 10,
    Resize = 11,
    Idle = 12,
    Device = 13,
    State = 14,
    Capture = 15,
}

#[derive(Clone, Copy, Debug)]
pub struct Failure {
    pub phase: Phase,
    pub code: HRESULT,
    pub removed: HRESULT,
    pub lost: bool,
}

impl Failure {
    pub fn new(phase: Phase, code: HRESULT) -> Self {
        Self {
            phase,
            code,
            removed: S_OK,
            lost: false,
        }
    }

    pub fn diagnostic(&self, frame: u64) -> Diagnostic {
        Diagnostic {
            phase: self.phase as u32,
            hresult: self.code.0,
            removed_reason: self.removed.0,
            lost: u32::from(self.lost),
            frame,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct Diagnostic {
    pub phase: u32,
    pub hresult: i32,
    pub removed_reason: i32,
    pub lost: u32,
    pub frame: u64,
}

const _: () = assert!(size_of::<Diagnostic>() == 24);

pub fn device_loss(code: HRESULT) -> bool {
    [
        DXGI_ERROR_DEVICE_REMOVED,
        DXGI_ERROR_DEVICE_RESET,
        DXGI_ERROR_DEVICE_HUNG,
        DXGI_ERROR_DRIVER_INTERNAL_ERROR,
    ]
    .contains(&code)
}
