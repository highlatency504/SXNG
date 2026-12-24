use windows::{Win32::Foundation::E_INVALIDARG, core::HRESULT};

#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Config = 1,
    Stream = 2,
    State = 3,
    RootSignature = 4,
    Shader = 5,
    Create = 6,
    Cache = 7,
    Binding = 8,
    Device = 9,
}

pub const NONE: u32 = u32::MAX;

#[derive(Clone, Copy, Debug)]
pub struct Failure {
    pub phase: Phase,
    pub code: HRESULT,
    pub subobject: u32,
    pub offset: u32,
    pub parameter: u32,
    pub range: u32,
}

impl Failure {
    pub fn new(phase: Phase, code: HRESULT) -> Self {
        Self {
            phase,
            code,
            subobject: NONE,
            offset: NONE,
            parameter: NONE,
            range: NONE,
        }
    }

    pub fn invalid(phase: Phase) -> Self {
        Self::new(phase, E_INVALIDARG)
    }

    pub fn at_subobject(self, subobject: u32, offset: usize) -> Self {
        Self {
            subobject,
            offset: u32::try_from(offset).unwrap_or(NONE),
            ..self
        }
    }

    pub fn at_parameter(self, parameter: usize, range: Option<usize>) -> Self {
        let index = |value: usize| u32::try_from(value).unwrap_or(NONE);
        Self {
            parameter: index(parameter),
            range: range.map_or(NONE, index),
            ..self
        }
    }

    pub fn diagnostic(&self) -> Diagnostic {
        Diagnostic {
            phase: self.phase as u32,
            hresult: self.code.0,
            subobject: self.subobject,
            offset: self.offset,
            parameter: self.parameter,
            range: self.range,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Diagnostic {
    pub phase: u32,
    pub hresult: i32,
    pub subobject: u32,
    pub offset: u32,
    pub parameter: u32,
    pub range: u32,
}

impl Default for Diagnostic {
    fn default() -> Self {
        Self {
            phase: 0,
            hresult: 0,
            subobject: NONE,
            offset: NONE,
            parameter: NONE,
            range: NONE,
        }
    }
}

const _: () = assert!(size_of::<Diagnostic>() == 24);
