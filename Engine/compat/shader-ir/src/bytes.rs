use crate::error::{Error, ErrorKind, Section};

#[derive(Clone, Copy)]
pub(crate) struct Reader<'a> {
    data: &'a [u8],
    base: usize,
    section: Section,
}

impl<'a> Reader<'a> {
    pub(crate) const fn new(data: &'a [u8], base: usize, section: Section) -> Self {
        Self {
            data,
            base,
            section,
        }
    }

    pub(crate) const fn error(&self, at: usize, kind: ErrorKind) -> Error {
        Error::new(self.section, self.base + at, kind)
    }

    pub(crate) fn bytes(&self, at: usize, size: usize) -> Result<&'a [u8], Error> {
        at.checked_add(size)
            .and_then(|end| self.data.get(at..end))
            .ok_or_else(|| {
                self.error(
                    at.min(self.data.len()),
                    ErrorKind::Truncated {
                        needed: size,
                        available: self.data.len().saturating_sub(at),
                    },
                )
            })
    }

    pub(crate) fn array<const N: usize>(&self, at: usize) -> Result<[u8; N], Error> {
        let mut out = [0; N];
        out.copy_from_slice(self.bytes(at, N)?);
        Ok(out)
    }

    pub(crate) fn u8(&self, at: usize) -> Result<u8, Error> {
        Ok(self.array::<1>(at)?[0])
    }

    pub(crate) fn u16(&self, at: usize) -> Result<u16, Error> {
        Ok(u16::from_le_bytes(self.array(at)?))
    }

    pub(crate) fn u32(&self, at: usize) -> Result<u32, Error> {
        Ok(u32::from_le_bytes(self.array(at)?))
    }

    pub(crate) fn records(&self, at: usize, count: usize, size: usize) -> Result<&'a [u8], Error> {
        let total = count
            .checked_mul(size)
            .ok_or_else(|| self.error(at, ErrorKind::InvalidSize(count)))?;
        self.bytes(at, total)
    }

    pub(crate) fn string(
        &self,
        table: &'a [u8],
        start: usize,
        at: usize,
    ) -> Result<&'a str, Error> {
        let invalid = || self.error(at, ErrorKind::InvalidString);
        let tail = table.get(start..).ok_or_else(invalid)?;
        let end = tail
            .iter()
            .position(|&byte| byte == 0)
            .ok_or_else(invalid)?;
        std::str::from_utf8(&tail[..end]).map_err(|_| invalid())
    }
}
