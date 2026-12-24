use std::{
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    ops::Range,
};

use serde::Serialize;

use super::{ImageKind, InspectError, invalid, u16_at, u32_at};

const DOS_HEADER_SIZE: usize = 64;
const PE_HEADER_SIZE: usize = 24;
const OPTIONAL_HEADER_SIZE: usize = 112;
const DIRECTORY_SIZE: usize = 8;
const SECTION_HEADER_SIZE: usize = 40;
const MAX_SECTIONS: u16 = 96;
const AMD64: u16 = 0x8664;
const PE32_PLUS: u16 = 0x20b;
const EXECUTABLE_IMAGE: u16 = 0x0002;
const DLL_IMAGE: u16 = 0x2000;
const EXECUTABLE_SECTION: u32 = 0x2000_0000;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Section {
    name: String,
    virtual_address: u32,
    virtual_size: u32,
    raw_offset: u32,
    raw_size: u32,
    characteristics: u32,
}

impl Section {
    fn virtual_range(&self) -> Range<u64> {
        range(self.virtual_address, self.virtual_size.max(self.raw_size))
    }

    fn raw_range(&self) -> Range<u64> {
        range(self.raw_offset, self.raw_size)
    }

    fn file_backed_rvas(&self) -> Range<u64> {
        range(self.virtual_address, self.raw_size)
    }
}

pub(super) struct Image {
    file: File,
    length: u64,
    headers_size: u32,
    image_size: u32,
    directories: Vec<(u32, u32)>,
    pub(super) entry_point: u32,
    pub(super) sections: Vec<Section>,
}

impl Image {
    pub(super) fn read(
        file: File,
        expected: Option<ImageKind>,
    ) -> Result<(Self, ImageKind), InspectError> {
        let metadata = file.metadata().map_err(|cause| InspectError::Io {
            phase: "open",
            cause,
        })?;
        if !metadata.is_file() {
            return Err(invalid("open", "image must be a regular file"));
        }

        let mut image = Self {
            file,
            length: metadata.len(),
            headers_size: 0,
            image_size: 0,
            directories: Vec::new(),
            entry_point: 0,
            sections: Vec::new(),
        };
        let kind = image.read_headers(expected)?;
        Ok((image, kind))
    }

    fn read_headers(&mut self, expected: Option<ImageKind>) -> Result<ImageKind, InspectError> {
        let dos = self.read_at::<DOS_HEADER_SIZE>(0, "headers")?;
        if &dos[..2] != b"MZ" {
            return Err(invalid("headers", "missing MZ signature"));
        }
        let pe_offset = u64::from(u32_at(&dos, 0x3c));
        if pe_offset < DOS_HEADER_SIZE as u64 {
            return Err(invalid("headers", "PE header overlaps DOS header"));
        }
        let pe = self.read_at::<PE_HEADER_SIZE>(pe_offset, "headers")?;
        if &pe[..4] != b"PE\0\0" {
            return Err(invalid("headers", "missing PE signature"));
        }
        let machine = u16_at(&pe, 4);
        if machine != AMD64 {
            return Err(InspectError::Unsupported { machine });
        }
        let section_count = u16_at(&pe, 6);
        if !(1..=MAX_SECTIONS).contains(&section_count) {
            return Err(invalid("sections", "section count is outside 1–96"));
        }
        let optional_size = usize::from(u16_at(&pe, 20));
        let characteristics = u16_at(&pe, 22);
        if characteristics & EXECUTABLE_IMAGE == 0 {
            return Err(invalid("headers", "expected a PE executable image"));
        }
        let kind = if characteristics & DLL_IMAGE != 0 {
            ImageKind::Dll
        } else {
            ImageKind::Executable
        };
        match expected {
            Some(ImageKind::Executable) if kind != ImageKind::Executable => {
                return Err(invalid("headers", "expected an executable image"));
            }
            Some(ImageKind::Dll) if kind != ImageKind::Dll => {
                return Err(invalid("headers", "expected a DLL image"));
            }
            _ => {}
        }
        if optional_size < OPTIONAL_HEADER_SIZE {
            return Err(invalid("headers", "optional header is too small for PE32+"));
        }

        let optional_offset = pe_offset + PE_HEADER_SIZE as u64;
        let optional = self.read_at::<OPTIONAL_HEADER_SIZE>(optional_offset, "headers")?;
        if u16_at(&optional, 0) != PE32_PLUS {
            return Err(invalid(
                "headers",
                "AMD64 image requires a PE32+ optional header",
            ));
        }
        self.entry_point = u32_at(&optional, 16);
        self.image_size = u32_at(&optional, 56);
        self.headers_size = u32_at(&optional, 60);

        let section_table = optional_offset + optional_size as u64;
        let section_table_end =
            section_table + u64::from(section_count) * SECTION_HEADER_SIZE as u64;
        if section_table_end > u64::from(self.headers_size)
            || u64::from(self.headers_size) > self.length
            || self.headers_size > self.image_size
        {
            return Err(invalid(
                "headers",
                "SizeOfHeaders does not contain the section table within the file and image",
            ));
        }

        let directory_count = u64::from(u32_at(&optional, 108));
        if directory_count * DIRECTORY_SIZE as u64 > (optional_size - OPTIONAL_HEADER_SIZE) as u64 {
            return Err(invalid(
                "headers",
                "data directory count exceeds the optional header",
            ));
        }
        for index in 0..directory_count.min((super::DELAY_IMPORT_DIRECTORY + 1) as u64) {
            let offset =
                optional_offset + OPTIONAL_HEADER_SIZE as u64 + index * DIRECTORY_SIZE as u64;
            let bytes = self.read_at::<DIRECTORY_SIZE>(offset, "headers")?;
            self.directories
                .push((u32_at(&bytes, 0), u32_at(&bytes, 4)));
        }

        for index in 0..u64::from(section_count) {
            let bytes = self.read_at::<SECTION_HEADER_SIZE>(
                section_table + index * SECTION_HEADER_SIZE as u64,
                "sections",
            )?;
            let name = &bytes[..8];
            let name = name.split(|&byte| byte == 0).next().unwrap_or_default();
            let section = Section {
                name: String::from_utf8_lossy(name)
                    .chars()
                    .map(|ch| if ch.is_control() { '\u{fffd}' } else { ch })
                    .collect(),
                virtual_address: u32_at(&bytes, 12),
                virtual_size: u32_at(&bytes, 8),
                raw_offset: u32_at(&bytes, 20),
                raw_size: u32_at(&bytes, 16),
                characteristics: u32_at(&bytes, 36),
            };
            self.validate_section(&section)?;
            self.sections.push(section);
        }

        if self.entry_point == 0 && kind == ImageKind::Dll {
            return Ok(kind);
        }
        let has_executable_entry = self.sections.iter().any(|section| {
            section.characteristics & EXECUTABLE_SECTION != 0
                && section
                    .file_backed_rvas()
                    .contains(&u64::from(self.entry_point))
        });
        if !has_executable_entry {
            return Err(invalid(
                "entry",
                "entry point is outside file-backed executable sections",
            ));
        }
        Ok(kind)
    }

    fn validate_section(&self, section: &Section) -> Result<(), InspectError> {
        let virtual_range = section.virtual_range();
        let raw_range = section.raw_range();
        let headers_end = u64::from(self.headers_size);
        if !virtual_range.is_empty()
            && (virtual_range.start < headers_end || virtual_range.end > u64::from(self.image_size))
        {
            return Err(invalid(
                "sections",
                "virtual section range is outside the image or overlaps headers",
            ));
        }
        if !raw_range.is_empty() && (raw_range.start < headers_end || raw_range.end > self.length) {
            return Err(invalid(
                "sections",
                "raw section range is outside the file or overlaps headers",
            ));
        }
        if self.sections.iter().any(|previous| {
            overlaps(&virtual_range, &previous.virtual_range())
                || overlaps(&raw_range, &previous.raw_range())
        }) {
            return Err(invalid("sections", "section ranges overlap"));
        }
        Ok(())
    }

    pub(super) fn directory(
        &self,
        index: usize,
        phase: &'static str,
    ) -> Result<Option<(u32, u32)>, InspectError> {
        let (rva, size) = self.directories.get(index).copied().unwrap_or_default();
        if (rva, size) == (0, 0) {
            return Ok(None);
        }
        if rva == 0 || size == 0 || range(rva, size).end > u64::from(self.image_size) {
            return Err(invalid(
                phase,
                "data directory range is outside the image or incomplete",
            ));
        }
        Ok(Some((rva, size)))
    }

    pub(super) fn read_rva<const N: usize>(
        &mut self,
        rva: u32,
        phase: &'static str,
    ) -> Result<[u8; N], InspectError> {
        let (offset, available) = self.file_span(rva, phase)?;
        if N as u64 > available {
            return Err(invalid(phase, "record crosses its file-backed range"));
        }
        self.read_at::<N>(offset, phase)
    }

    pub(super) fn read_rva_prefix<'a>(
        &mut self,
        rva: u32,
        buffer: &'a mut [u8],
        phase: &'static str,
    ) -> Result<&'a [u8], InspectError> {
        let (offset, available) = self.file_span(rva, phase)?;
        let count = (buffer.len() as u64).min(available) as usize;
        self.read_into(offset, &mut buffer[..count], phase)?;
        Ok(&buffer[..count])
    }

    fn file_span(&self, rva: u32, phase: &'static str) -> Result<(u64, u64), InspectError> {
        if rva < self.headers_size {
            return Ok((u64::from(rva), u64::from(self.headers_size - rva)));
        }
        let rva = u64::from(rva);
        for section in &self.sections {
            let file_backed = section.file_backed_rvas();
            if file_backed.contains(&rva) {
                return Ok((
                    u64::from(section.raw_offset) + (rva - file_backed.start),
                    file_backed.end - rva,
                ));
            }
        }
        Err(invalid(phase, "RVA has no file-backed data"))
    }

    fn read_at<const N: usize>(
        &mut self,
        offset: u64,
        phase: &'static str,
    ) -> Result<[u8; N], InspectError> {
        let mut buffer = [0; N];
        self.read_into(offset, &mut buffer, phase)?;
        Ok(buffer)
    }

    fn read_into(
        &mut self,
        offset: u64,
        buffer: &mut [u8],
        phase: &'static str,
    ) -> Result<(), InspectError> {
        if offset > self.length || buffer.len() as u64 > self.length - offset {
            return Err(invalid(phase, "file is truncated"));
        }
        self.file
            .seek(SeekFrom::Start(offset))
            .and_then(|_| self.file.read_exact(buffer))
            .map_err(|cause| {
                if cause.kind() == io::ErrorKind::UnexpectedEof {
                    invalid(phase, "file is truncated")
                } else {
                    InspectError::Io { phase, cause }
                }
            })
    }
}

fn range(start: u32, size: u32) -> Range<u64> {
    u64::from(start)..u64::from(start) + u64::from(size)
}

fn overlaps(left: &Range<u64>, right: &Range<u64>) -> bool {
    !left.is_empty() && !right.is_empty() && left.start < right.end && right.start < left.end
}
