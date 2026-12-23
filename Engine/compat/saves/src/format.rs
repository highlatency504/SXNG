use std::{collections::BTreeMap, io, ptr};

use windows_sys::Win32::{
    Foundation::RtlNtStatusToDosError,
    Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash},
};

use crate::{MAX_BLOBS, MAX_CONTAINER_BYTES, MAX_NAME_BYTES};

const MAGIC: [u8; 8] = *b"SXNGSAVE";
const VERSION: u32 = 1;
const DIGEST_BYTES: usize = 32;
const HEADER_BYTES: usize = MAGIC.len() + 2 * size_of::<u32>();
const BLOB_HEADER_BYTES: usize = 2 * size_of::<u32>();

pub(crate) const MAX_FILE_BYTES: u64 = (HEADER_BYTES
    + MAX_BLOBS * (BLOB_HEADER_BYTES + MAX_NAME_BYTES)
    + MAX_CONTAINER_BYTES
    + DIGEST_BYTES) as u64;

pub(crate) enum Decoded {
    Intact(BTreeMap<String, Vec<u8>>),
    Damaged,
    Unsupported(u32),
}

pub(crate) fn encode(blobs: &BTreeMap<&str, &[u8]>) -> io::Result<Vec<u8>> {
    let length = blobs
        .iter()
        .map(|(name, bytes)| BLOB_HEADER_BYTES + name.len() + bytes.len())
        .sum::<usize>();
    let mut file = Vec::new();
    file.try_reserve_exact(HEADER_BYTES + length + DIGEST_BYTES)?;
    file.extend_from_slice(&MAGIC);
    file.extend_from_slice(&VERSION.to_le_bytes());
    file.extend_from_slice(&(blobs.len() as u32).to_le_bytes());
    for (name, bytes) in blobs {
        file.extend_from_slice(&(name.len() as u32).to_le_bytes());
        file.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
        file.extend_from_slice(name.as_bytes());
        file.extend_from_slice(bytes);
    }
    let digest = sha256(&file)?;
    file.extend_from_slice(&digest);
    Ok(file)
}

pub(crate) fn decode(file: &[u8]) -> io::Result<Decoded> {
    let Some((content, digest)) = file.split_last_chunk::<DIGEST_BYTES>() else {
        return Ok(Decoded::Damaged);
    };
    if !content.starts_with(&MAGIC) || sha256(content)? != *digest {
        return Ok(Decoded::Damaged);
    }
    let mut reader = Reader(&content[MAGIC.len()..]);
    Ok(match reader.number() {
        Some(VERSION) => reader.blobs().map_or(Decoded::Damaged, Decoded::Intact),
        Some(version) => Decoded::Unsupported(version),
        None => Decoded::Damaged,
    })
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, length: usize) -> Option<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(length)?;
        self.0 = rest;
        Some(taken)
    }

    fn number(&mut self) -> Option<u32> {
        self.take(size_of::<u32>())?
            .try_into()
            .ok()
            .map(u32::from_le_bytes)
    }

    fn blobs(mut self) -> Option<BTreeMap<String, Vec<u8>>> {
        let mut blobs = BTreeMap::new();
        for _ in 0..self.number()? {
            let name_length = self.number()? as usize;
            let length = self.number()? as usize;
            let name = std::str::from_utf8(self.take(name_length)?).ok()?;
            let bytes = self.take(length)?.to_vec();
            if blobs.insert(name.to_owned(), bytes).is_some() {
                return None;
            }
        }
        self.0.is_empty().then_some(blobs)
    }
}

fn sha256(bytes: &[u8]) -> io::Result<[u8; DIGEST_BYTES]> {
    let length = u32::try_from(bytes.len()).map_err(io::Error::other)?;
    let mut digest = [0; DIGEST_BYTES];
    let status = unsafe {
        BCryptHash(
            BCRYPT_SHA256_ALG_HANDLE,
            ptr::null(),
            0,
            bytes.as_ptr(),
            length,
            digest.as_mut_ptr(),
            DIGEST_BYTES as u32,
        )
    };
    if status < 0 {
        let code = unsafe { RtlNtStatusToDosError(status) };
        return Err(io::Error::from_raw_os_error(code as i32));
    }
    Ok(digest)
}
