use std::fmt;

const E_NOTIMPL: i32 = 0x8000_4001_u32 as i32;
const E_INVALIDARG: i32 = 0x8007_0057_u32 as i32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Unsupported(&'static str),
    Invalid(&'static str),
    Misaligned {
        field: &'static str,
        alignment: u64,
    },
    Limit {
        field: &'static str,
        maximum: u64,
    },
    Unmapped {
        field: &'static str,
        address: u64,
    },
    TooSmall {
        address: u64,
        required: u64,
        available: u64,
    },
    Overlap {
        address: u64,
    },
    NoStructure {
        address: u64,
    },
    Host(i32),
}

impl Error {
    pub fn hresult(&self) -> i32 {
        match self {
            Self::Unsupported(_) => E_NOTIMPL,
            Self::Host(code) => *code,
            _ => E_INVALIDARG,
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unsupported(what) => write!(formatter, "unsupported: {what}"),
            Self::Invalid(what) => write!(formatter, "invalid {what}"),
            Self::Misaligned { field, alignment } => {
                write!(formatter, "{field} is not aligned to {alignment} bytes")
            }
            Self::Limit { field, maximum } => write!(formatter, "{field} exceeds {maximum}"),
            Self::Unmapped { field, address } => {
                write!(formatter, "{field} at {address:#x} is not mapped")
            }
            Self::TooSmall {
                address,
                required,
                available,
            } => {
                write!(
                    formatter,
                    "structure at {address:#x} needs {required} bytes and has {available}"
                )
            }
            Self::Overlap { address } => write!(
                formatter,
                "range at {address:#x} overlaps a registered range"
            ),
            Self::NoStructure { address } => write!(formatter, "no structure at {address:#x}"),
            Self::Host(code) => write!(formatter, "host error {code:#010x}"),
        }
    }
}

impl std::error::Error for Error {}
