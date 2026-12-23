mod image;

use std::{fmt, fs::File, io, path::Path};

use serde::Serialize;

use image::{Image, Section};

const IMPORT_DIRECTORY: usize = 1;
const TLS_DIRECTORY: usize = 9;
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
    let imports = read_imports(&mut image)?;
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

fn read_imports(image: &mut Image) -> Result<Vec<String>, InspectError> {
    let Some((rva, size)) = image.directory(IMPORT_DIRECTORY, "imports")? else {
        return Ok(Vec::new());
    };

    let mut imports = Vec::new();
    let descriptor_size = IMPORT_DESCRIPTOR_SIZE as u32;
    for index in 0..(size / descriptor_size).min(MAX_IMPORTS + 1) {
        let descriptor =
            image.read_rva::<IMPORT_DESCRIPTOR_SIZE>(rva + index * descriptor_size, "imports")?;
        if descriptor.iter().all(|&byte| byte == 0) {
            return Ok(imports);
        }
        if index == MAX_IMPORTS {
            break;
        }

        let name_rva = u32_at(&descriptor, 12);
        if name_rva == 0 {
            return Err(invalid("imports", "import descriptor has no module name"));
        }
        let mut bytes = [0; MAX_MODULE_NAME_BYTES];
        let bytes = image.read_rva_prefix(name_rva, &mut bytes, "imports")?;
        let name_end = bytes
            .iter()
            .position(|&byte| byte == 0)
            .ok_or_else(|| invalid("imports", "import module name is unterminated or too long"))?;
        let name = &bytes[..name_end];
        if name.is_empty() || !name.iter().all(|&byte| (0x20..=0x7e).contains(&byte)) {
            return Err(invalid(
                "imports",
                "import module name is not printable ASCII",
            ));
        }
        imports.push(String::from_utf8_lossy(name).into_owned());
    }
    Err(invalid(
        "imports",
        "import table has no terminator within its size and descriptor limit",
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
