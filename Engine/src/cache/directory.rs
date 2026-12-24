use std::{
    ffi::OsString,
    fs::{self, File, OpenOptions},
    io,
    os::windows::{
        ffi::OsStringExt,
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Path, PathBuf},
};

use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
    FILE_SHARE_READ, FILE_SHARE_WRITE, GetFinalPathNameByHandleW,
};

pub(super) struct Directory {
    path: PathBuf,
    _held: File,
}

impl Directory {
    pub(super) fn root(path: &Path, create: bool) -> io::Result<Self> {
        if create {
            fs::create_dir_all(path)?;
        }
        let held = open_directory(path)?;
        let path = final_path(&held)?;
        Ok(Self { path, _held: held })
    }

    pub(super) fn child(&self, name: &str, create: bool) -> io::Result<Self> {
        let path = self.path.join(name);
        if create {
            match fs::create_dir(&path) {
                Err(error) if error.kind() != io::ErrorKind::AlreadyExists => return Err(error),
                _ => {}
            }
        }
        let held = open_directory(&path)?;
        Ok(Self { path, _held: held })
    }

    pub(super) fn path(&self) -> &Path {
        &self.path
    }
}

fn open_directory(path: &Path) -> io::Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    let metadata = file.metadata()?;
    if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "cache directory must not be a reparse point",
        ));
    }
    if !metadata.is_dir() {
        return Err(io::ErrorKind::NotADirectory.into());
    }
    Ok(file)
}

fn final_path(held: &File) -> io::Result<PathBuf> {
    let mut buffer = vec![0_u16; 256];
    loop {
        let capacity = u32::try_from(buffer.len()).map_err(io::Error::other)?;
        let length = unsafe {
            GetFinalPathNameByHandleW(held.as_raw_handle(), buffer.as_mut_ptr(), capacity, 0)
        } as usize;
        if length == 0 {
            return Err(io::Error::last_os_error());
        }
        if length < buffer.len() {
            return Ok(OsString::from_wide(&buffer[..length]).into());
        }
        buffer.resize(length.checked_add(1).ok_or(io::ErrorKind::InvalidData)?, 0);
    }
}
