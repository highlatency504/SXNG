use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::windows::{
        ffi::OsStrExt,
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::Path,
    process,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    thread,
    time::{Duration, SystemTime},
};

use windows_sys::Win32::{
    Foundation::{ERROR_ALREADY_EXISTS, ERROR_SHARING_VIOLATION},
    Storage::FileSystem::{
        DELETE, FILE_ATTRIBUTE_REPARSE_POINT, FILE_DISPOSITION_FLAG_DELETE,
        FILE_DISPOSITION_FLAG_POSIX_SEMANTICS, FILE_DISPOSITION_INFO, FILE_DISPOSITION_INFO_EX,
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_GENERIC_READ, FILE_GENERIC_WRITE,
        FILE_INFO_BY_HANDLE_CLASS, FILE_RENAME_INFO, FILE_SHARE_DELETE, FILE_SHARE_READ,
        FileDispositionInfo, FileDispositionInfoEx, FileRenameInfo, SetFileInformationByHandle,
    },
};

use crate::digest::Digest;

const MAGIC: [u8; 8] = *b"SXNGCONV";
const CONTAINER_VERSION: u32 = 1;
const PREAMBLE_LENGTH: usize = 52;
const HEADER_LENGTH: usize = PREAMBLE_LENGTH + Digest::LENGTH;
const LONGEST_SHARING_PAUSE: Duration = Duration::from_millis(16);

static TEMPORARIES: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy)]
pub(super) enum Access {
    Read,
    ReadAndRemove,
}

pub(super) enum Race {
    Won,
    Lost,
}

pub(super) fn open(path: &Path, access: Access) -> io::Result<File> {
    let access = match access {
        Access::Read => FILE_GENERIC_READ,
        Access::ReadAndRemove => FILE_GENERIC_READ | DELETE,
    };
    let mut pause = Duration::from_millis(1);
    loop {
        match OpenOptions::new()
            .access_mode(access)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_DELETE)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)
        {
            Err(error)
                if error.raw_os_error() == Some(ERROR_SHARING_VIOLATION as i32)
                    && pause <= LONGEST_SHARING_PAUSE =>
            {
                thread::sleep(pause);
                pause *= 2;
            }
            outcome => return outcome,
        }
    }
}

pub(super) fn validated_payload(mut file: &File, key: &Digest) -> io::Result<Option<Arc<[u8]>>> {
    let metadata = file.metadata()?;
    if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Ok(None);
    }
    let Some(length) = metadata.len().checked_sub(HEADER_LENGTH as u64) else {
        return Ok(None);
    };
    let mut header = [0; HEADER_LENGTH];
    file.read_exact(&mut header)?;
    let (preamble, expected_digest) = header.split_at(PREAMBLE_LENGTH);
    if preamble != encode_preamble(key, length) {
        return Ok(None);
    }
    let mut payload = Vec::new();
    payload
        .try_reserve_exact(usize::try_from(length).map_err(io::Error::other)?)
        .map_err(io::Error::from)?;
    file.take(length).read_to_end(&mut payload)?;
    if payload.len() as u64 != length || Digest::of(&payload)?.as_bytes() != expected_digest {
        return Ok(None);
    }
    Ok(Some(payload.into()))
}

pub(super) fn publish(
    staging: &Path,
    destination: &Path,
    key: &Digest,
    payload: &[u8],
) -> io::Result<Race> {
    let digest = Digest::of(payload)?;
    let mut file = create_temporary(staging)?;
    let race = (|| {
        file.write_all(&encode_preamble(key, payload.len() as u64))?;
        file.write_all(digest.as_bytes())?;
        file.write_all(payload)?;
        rename(&file, destination)
    })();
    if !matches!(race, Ok(Race::Won)) {
        let _ = remove(&file);
    }
    race
}

pub(super) fn remove(file: &File) -> io::Result<()> {
    let unlinked_at_close = FILE_DISPOSITION_INFO_EX {
        Flags: FILE_DISPOSITION_FLAG_DELETE | FILE_DISPOSITION_FLAG_POSIX_SEMANTICS,
    };
    set_information(file, FileDispositionInfoEx, &unlinked_at_close).or_else(|_| {
        let unlinked_after_last_reader = FILE_DISPOSITION_INFO { DeleteFile: true };
        set_information(file, FileDispositionInfo, &unlinked_after_last_reader)
    })
}

pub(super) fn remove_abandoned_temporaries(staging: &Path) -> io::Result<()> {
    for entry in fs::read_dir(staging)?.map_while(Result::ok) {
        if entry
            .path()
            .extension()
            .is_none_or(|extension| extension != "tmp")
        {
            continue;
        }
        let Ok(file) = OpenOptions::new()
            .access_mode(DELETE)
            .share_mode(0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(entry.path())
        else {
            continue;
        };
        if file.metadata().is_ok_and(|metadata| {
            metadata.is_file() && metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0
        }) {
            let _ = remove(&file);
        }
    }
    Ok(())
}

fn encode_preamble(key: &Digest, payload_length: u64) -> [u8; PREAMBLE_LENGTH] {
    let mut preamble = [0; PREAMBLE_LENGTH];
    preamble[..8].copy_from_slice(&MAGIC);
    preamble[8..12].copy_from_slice(&CONTAINER_VERSION.to_le_bytes());
    preamble[12..44].copy_from_slice(key.as_bytes());
    preamble[44..].copy_from_slice(&payload_length.to_le_bytes());
    preamble
}

fn create_temporary(staging: &Path) -> io::Result<File> {
    let created = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos());
    let sequence = TEMPORARIES.fetch_add(1, Ordering::Relaxed);
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .access_mode(FILE_GENERIC_WRITE | DELETE)
        .share_mode(0)
        .open(staging.join(format!("{:x}-{sequence:x}-{created:x}.tmp", process::id())))
}

fn rename(file: &File, destination: &Path) -> io::Result<Race> {
    let name: Vec<u16> = destination.as_os_str().encode_wide().collect();
    let name_bytes = size_of_val(&name[..]);
    let mut buffer = vec![0_u64; (size_of::<FILE_RENAME_INFO>() + name_bytes).div_ceil(8)];
    let buffer_bytes = u32::try_from(size_of_val(&buffer[..])).map_err(io::Error::other)?;
    let information = buffer.as_mut_ptr().cast::<FILE_RENAME_INFO>();
    let renamed = unsafe {
        (*information).Anonymous.ReplaceIfExists = false;
        (*information).FileNameLength = name_bytes as u32;
        (&raw mut (*information).FileName)
            .cast::<u16>()
            .copy_from_nonoverlapping(name.as_ptr(), name.len());
        SetFileInformationByHandle(
            file.as_raw_handle(),
            FileRenameInfo,
            information.cast(),
            buffer_bytes,
        )
    };
    if renamed != 0 {
        return Ok(Race::Won);
    }
    let error = io::Error::last_os_error();
    if error.raw_os_error() == Some(ERROR_ALREADY_EXISTS as i32) {
        return Ok(Race::Lost);
    }
    Err(error)
}

fn set_information<T>(
    file: &File,
    class: FILE_INFO_BY_HANDLE_CLASS,
    information: &T,
) -> io::Result<()> {
    let updated = unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle(),
            class,
            (&raw const *information).cast(),
            size_of::<T>() as u32,
        )
    };
    if updated == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}
