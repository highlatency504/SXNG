mod image;
mod linkage;

use std::{fmt, fs::File, io, path::Path};

use serde::Serialize;

use image::{Image, Section};
pub use linkage::{ImportedModule, Symbol, exported_symbols, imported_modules};

const IMPORT_DIRECTORY: usize = 1;
const TLS_DIRECTORY: usize = 9;
const DELAY_IMPORT_DIRECTORY: usize = 13;
const IMPORT_DESCRIPTOR_SIZE: usize = 20;
const TLS_DIRECTORY_SIZE: usize = 40;
const MAX_IMPORTS: u32 = 4096;
const MAX_MODULE_NAME_BYTES: usize = 256;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ImageKind {
    Executable,
    Dll,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Inspection {
    architecture: &'static str,
    entry_point_rva: u32,
    sections: Vec<Section>,
    imports: Vec<String>,
    has_tls: bool,
}

#[derive(Debug)]
pub enum InspectError {
    Io {
        phase: &'static str,
        cause: io::Error,
    },
    Unsupported {
        machine: u16,
    },
    Invalid {
        phase: &'static str,
        reason: &'static str,
    },
}

impl InspectError {
    pub fn phase(&self) -> &'static str {
        match self {
            Self::Io { phase, .. } | Self::Invalid { phase, .. } => phase,
            Self::Unsupported { .. } => "headers",
        }
    }
}

impl fmt::Display for InspectError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io { cause, .. } => cause.fmt(formatter),
            Self::Unsupported { machine } => {
                write!(formatter, "expected AMD64, found machine 0x{machine:04X}")
            }
            Self::Invalid { reason, .. } => formatter.write_str(reason),
        }
    }
}

impl std::error::Error for InspectError {}

pub fn inspect(path: &Path) -> Result<Inspection, InspectError> {
    let file = File::open(path).map_err(|cause| InspectError::Io {
        phase: "open",
        cause,
    })?;
    inspect_file(file, Some(ImageKind::Executable)).map(|(_, inspection)| inspection)
}

pub fn inspect_dll(file: File) -> Result<Inspection, InspectError> {
    inspect_file(file, Some(ImageKind::Dll)).map(|(_, inspection)| inspection)
}

pub fn inspect_kind(file: File) -> Result<ImageKind, InspectError> {
    inspect_file(file, None).map(|(kind, _)| kind)
}

fn inspect_file(
    file: File,
    expected: Option<ImageKind>,
) -> Result<(ImageKind, Inspection), InspectError> {
    let (mut image, kind) = Image::read(file, expected)?;
    let imports = linkage::import_descriptors(&mut image)?
        .into_iter()
        .map(|descriptor| descriptor.name)
        .collect();
    let has_tls = match image.directory(TLS_DIRECTORY, "tls")? {
        Some((rva, size)) => {
            if size < TLS_DIRECTORY_SIZE as u32 {
                return Err(invalid("tls", "PE32+ TLS directory is too small"));
            }
            image.read_rva::<TLS_DIRECTORY_SIZE>(rva, "tls")?;
            true
        }
        None => false,
    };

    Ok((
        kind,
        Inspection {
            architecture: "x86_64",
            entry_point_rva: image.entry_point,
            sections: image.sections,
            imports,
            has_tls,
        },
    ))
}

fn invalid(phase: &'static str, reason: &'static str) -> InspectError {
    InspectError::Invalid { phase, reason }
}

fn u16_at(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes([bytes[offset], bytes[offset + 1]])
}

fn u32_at(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes([
        bytes[offset],
        bytes[offset + 1],
        bytes[offset + 2],
        bytes[offset + 3],
    ])
}
