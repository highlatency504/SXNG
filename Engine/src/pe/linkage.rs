use std::{collections::HashSet, fmt, fs::File};

use super::{
    DELAY_IMPORT_DIRECTORY, IMPORT_DESCRIPTOR_SIZE, IMPORT_DIRECTORY, InspectError, MAX_IMPORTS,
    MAX_MODULE_NAME_BYTES, image::Image, invalid, u16_at, u32_at,
};

const EXPORT_DIRECTORY: usize = 0;
const EXPORT_DIRECTORY_SIZE: usize = 40;
const DELAY_DESCRIPTOR_SIZE: usize = 32;
const DELAY_RVA_ATTRIBUTE: u32 = 1;
const MAX_SYMBOLS: u32 = 1 << 16;
const MAX_SYMBOL_NAME_BYTES: usize = 4096;
const ORDINAL_FLAG: u64 = 1 << 63;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Symbol {
    Name(String),
    Ordinal(u16),
}

impl fmt::Display for Symbol {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Name(name) => formatter.write_str(name),
            Self::Ordinal(ordinal) => write!(formatter, "#{ordinal}"),
        }
    }
}

pub struct ImportedModule {
    pub name: String,
    pub delayed: bool,
    pub symbols: Vec<Symbol>,
}

pub fn imported_modules(file: File) -> Result<Vec<ImportedModule>, InspectError> {
    let (mut image, _) = Image::read(file, None)?;
    let mut remaining = MAX_SYMBOLS;
    let immediate = import_descriptors(&mut image)?;
    let delayed = delay_descriptors(&mut image)?;
    let immediate = immediate.into_iter().map(|descriptor| (descriptor, false));
    let delayed = delayed.into_iter().map(|descriptor| (descriptor, true));
    immediate
        .chain(delayed)
        .map(|(descriptor, delayed)| {
            Ok(ImportedModule {
                symbols: symbols(&mut image, descriptor.thunks, &mut remaining)?,
                name: descriptor.name,
                delayed,
            })
        })
        .collect()
}

pub fn exported_symbols(file: File) -> Result<HashSet<Symbol>, InspectError> {
    let (mut image, _) = Image::read(file, None)?;
    let Some((rva, size)) = image.directory(EXPORT_DIRECTORY, "exports")? else {
        return Ok(HashSet::new());
    };
    if size < EXPORT_DIRECTORY_SIZE as u32 {
        return Err(invalid("exports", "export directory is too small"));
    }
    let directory = image.read_rva::<EXPORT_DIRECTORY_SIZE>(rva, "exports")?;
    let base = u32_at(&directory, 16);
    let functions = u32_at(&directory, 20);
    let names = u32_at(&directory, 24);
    if functions > MAX_SYMBOLS || names > MAX_SYMBOLS {
        return Err(invalid("exports", "export count exceeds the limit"));
    }
    let mut exported = HashSet::new();
    for index in 0..functions {
        let entry = element(u32_at(&directory, 28), index, 4, "exports")?;
        let address = u32::from_le_bytes(image.read_rva(entry, "exports")?);
        if address != 0
            && let Ok(ordinal) = u16::try_from(u64::from(base) + u64::from(index))
        {
            exported.insert(Symbol::Ordinal(ordinal));
        }
    }
    for index in 0..names {
        let entry = element(u32_at(&directory, 32), index, 4, "exports")?;
        let name = u32::from_le_bytes(image.read_rva(entry, "exports")?);
        exported.insert(Symbol::Name(text::<MAX_SYMBOL_NAME_BYTES>(
            &mut image, name, "exports",
        )?));
    }
    Ok(exported)
}

pub(super) struct ImportDescriptor {
    pub(super) name: String,
    thunks: u32,
}

pub(super) fn import_descriptors(image: &mut Image) -> Result<Vec<ImportDescriptor>, InspectError> {
    let Some((rva, size)) = image.directory(IMPORT_DIRECTORY, "imports")? else {
        return Ok(Vec::new());
    };

    let mut descriptors = Vec::new();
    let descriptor_size = IMPORT_DESCRIPTOR_SIZE as u32;
    for index in 0..(size / descriptor_size).min(MAX_IMPORTS + 1) {
        let descriptor =
            image.read_rva::<IMPORT_DESCRIPTOR_SIZE>(rva + index * descriptor_size, "imports")?;
        if descriptor.iter().all(|&byte| byte == 0) {
            return Ok(descriptors);
        }
        if index == MAX_IMPORTS {
            break;
        }

        let name_rva = u32_at(&descriptor, 12);
        if name_rva == 0 {
            return Err(invalid("imports", "import descriptor has no module name"));
        }
        let lookup = u32_at(&descriptor, 0);
        descriptors.push(ImportDescriptor {
            name: text::<MAX_MODULE_NAME_BYTES>(image, name_rva, "imports")?,
            thunks: if lookup == 0 {
                u32_at(&descriptor, 16)
            } else {
                lookup
            },
        });
    }
    Err(invalid(
        "imports",
        "import table has no terminator within its size and descriptor limit",
    ))
}

fn delay_descriptors(image: &mut Image) -> Result<Vec<ImportDescriptor>, InspectError> {
    let phase = "delayImports";
    let Some((rva, size)) = image.directory(DELAY_IMPORT_DIRECTORY, phase)? else {
        return Ok(Vec::new());
    };
    let mut descriptors = Vec::new();
    for index in 0..(size / DELAY_DESCRIPTOR_SIZE as u32).min(MAX_IMPORTS + 1) {
        let entry = element(rva, index, DELAY_DESCRIPTOR_SIZE as u32, phase)?;
        let descriptor = image.read_rva::<DELAY_DESCRIPTOR_SIZE>(entry, phase)?;
        if descriptor.iter().all(|&byte| byte == 0) {
            return Ok(descriptors);
        }
        if index == MAX_IMPORTS {
            break;
        }
        if u32_at(&descriptor, 0) & DELAY_RVA_ATTRIBUTE == 0 {
            return Err(invalid(phase, "delay import descriptor does not use RVAs"));
        }
        descriptors.push(ImportDescriptor {
            name: text::<MAX_MODULE_NAME_BYTES>(image, u32_at(&descriptor, 4), phase)?,
            thunks: u32_at(&descriptor, 16),
        });
    }
    Err(invalid(
        phase,
        "delay import table has no terminator within its size and descriptor limit",
    ))
}

fn symbols(
    image: &mut Image,
    thunks: u32,
    remaining: &mut u32,
) -> Result<Vec<Symbol>, InspectError> {
    let mut symbols = Vec::new();
    for index in 0.. {
        let entry = element(thunks, index, 8, "imports")?;
        let thunk = u64::from_le_bytes(image.read_rva(entry, "imports")?);
        if thunk == 0 {
            break;
        }
        *remaining = remaining
            .checked_sub(1)
            .ok_or_else(|| invalid("imports", "imported symbol count exceeds the limit"))?;
        symbols.push(if thunk & ORDINAL_FLAG != 0 {
            Symbol::Ordinal(u16_at(&thunk.to_le_bytes(), 0))
        } else {
            let name = u32::try_from(thunk)
                .ok()
                .and_then(|hint| hint.checked_add(2))
                .ok_or_else(|| invalid("imports", "imported symbol address is invalid"))?;
            Symbol::Name(text::<MAX_SYMBOL_NAME_BYTES>(image, name, "imports")?)
        });
    }
    Ok(symbols)
}

fn element(table: u32, index: u32, size: u32, phase: &'static str) -> Result<u32, InspectError> {
    index
        .checked_mul(size)
        .and_then(|offset| table.checked_add(offset))
        .ok_or_else(|| invalid(phase, "table address is outside the image"))
}

fn text<const LIMIT: usize>(
    image: &mut Image,
    rva: u32,
    phase: &'static str,
) -> Result<String, InspectError> {
    let mut bytes = [0; LIMIT];
    let bytes = image.read_rva_prefix(rva, &mut bytes, phase)?;
    let end = bytes
        .iter()
        .position(|&byte| byte == 0)
        .ok_or_else(|| invalid(phase, "module or symbol name is unterminated or too long"))?;
    let name = &bytes[..end];
    if name.is_empty() || !name.iter().all(|&byte| (0x20..=0x7e).contains(&byte)) {
        return Err(invalid(
            phase,
            "module or symbol name is not printable ASCII",
        ));
    }
    Ok(String::from_utf8_lossy(name).into_owned())
}
