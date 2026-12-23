use std::{
    fs::{File, OpenOptions},
    io::{self, Read, Write},
    os::windows::{
        fs::{MetadataExt, OpenOptionsExt},
        io::{AsRawHandle, FromRawHandle},
    },
    path::Path,
    ptr,
};

use windows_sys::{
    Wdk::{
        Foundation::OBJECT_ATTRIBUTES,
        Storage::FileSystem::{
            FILE_CREATE, FILE_NON_DIRECTORY_FILE, FILE_OPEN, FILE_OPEN_REPARSE_POINT,
            FILE_SYNCHRONOUS_IO_NONALERT, NtCreateFile,
        },
    },
    Win32::{
        Foundation::{
            INVALID_HANDLE_VALUE, OBJ_CASE_INSENSITIVE, OBJ_DONT_REPARSE, RtlNtStatusToDosError,
            STATUS_FILE_IS_A_DIRECTORY, STATUS_OBJECT_NAME_COLLISION,
            STATUS_REPARSE_POINT_ENCOUNTERED, UNICODE_STRING,
        },
        Storage::FileSystem::{
            BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_NORMAL, FILE_ATTRIBUTE_REPARSE_POINT,
            FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_GENERIC_READ,
            FILE_GENERIC_WRITE, FILE_SHARE_READ, FILE_SHARE_WRITE, GetFileInformationByHandle,
        },
        System::IO::IO_STATUS_BLOCK,
    },
};

use super::{resources::Resources, services::Status};

const MAX_OPEN_FILES: usize = 32;
pub(super) const MAX_NAME_BYTES: u32 = 64;
pub(super) const MAX_TRANSFER_BYTES: u32 = 65_536;

struct OpenFile {
    file: File,
    writable: bool,
}

pub(super) struct Files {
    root: File,
    handles: Resources<OpenFile>,
}

impl Files {
    pub(super) fn new(path: &Path) -> io::Result<Self> {
        let root = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)?;
        let metadata = root.metadata()?;
        if !metadata.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::NotADirectory,
                "state path must be a directory",
            ));
        }
        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "state directory must not be a reparse point",
            ));
        }
        Ok(Self {
            root,
            handles: Resources::new(MAX_OPEN_FILES),
        })
    }

    pub(super) fn open(&mut self, name: &[u8], mode: u32) -> Result<u32, Status> {
        let writable = match mode {
            1 => false,
            2 => true,
            _ => return Err(Status::InvalidArgument),
        };
        if !valid_name(name) {
            return Err(Status::InvalidPath);
        }
        self.handles.open(|| {
            let file = open_relative(&self.root, name, writable)?;
            Ok(OpenFile { file, writable })
        })
    }

    pub(super) fn read(&mut self, id: u32, buffer: &mut [u8]) -> Result<usize, Status> {
        self.handles
            .get_mut(id)?
            .file
            .read(buffer)
            .map_err(|_| Status::Io)
    }

    pub(super) fn write(&mut self, id: u32, buffer: &[u8]) -> Result<usize, Status> {
        let handle = self.handles.get_mut(id)?;
        if !handle.writable {
            return Err(Status::AccessDenied);
        }
        handle.file.write(buffer).map_err(|_| Status::Io)
    }

    pub(super) fn close(&mut self, id: u32) -> Result<(), Status> {
        self.handles.close(id).map(drop)
    }

    pub(super) fn finish(&mut self) -> usize {
        self.handles.take_all().len()
    }
}

fn valid_name(name: &[u8]) -> bool {
    if name.is_empty()
        || name.len() > MAX_NAME_BYTES as usize
        || !name[0].is_ascii_alphanumeric()
        || name.ends_with(b".")
        || !name
            .iter()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(byte))
    {
        return false;
    }
    let stem = name.split(|&byte| byte == b'.').next().unwrap_or_default();
    let reserved = [b"CON", b"PRN", b"AUX", b"NUL"]
        .iter()
        .any(|name| stem.eq_ignore_ascii_case(*name));
    let numbered_device = stem.len() == 4
        && stem[3].is_ascii_digit()
        && (stem[..3].eq_ignore_ascii_case(b"COM") || stem[..3].eq_ignore_ascii_case(b"LPT"));
    !reserved && !numbered_device
}

fn open_relative(root: &File, name: &[u8], writable: bool) -> Result<File, Status> {
    let mut name: Vec<u16> = name.iter().copied().map(u16::from).collect();
    let length = (name.len() * size_of::<u16>()) as u16;
    let name = UNICODE_STRING {
        Length: length,
        MaximumLength: length,
        Buffer: name.as_mut_ptr(),
    };
    let attributes = OBJECT_ATTRIBUTES {
        Length: size_of::<OBJECT_ATTRIBUTES>() as u32,
        RootDirectory: root.as_raw_handle(),
        ObjectName: &name,
        Attributes: OBJ_CASE_INSENSITIVE | OBJ_DONT_REPARSE,
        SecurityDescriptor: ptr::null(),
        SecurityQualityOfService: ptr::null(),
    };
    let (access, share, disposition) = if writable {
        (FILE_GENERIC_READ | FILE_GENERIC_WRITE, 0, FILE_CREATE)
    } else {
        (FILE_GENERIC_READ, FILE_SHARE_READ, FILE_OPEN)
    };
    let mut handle = ptr::null_mut();
    let mut result = IO_STATUS_BLOCK::default();
    let status = unsafe {
        NtCreateFile(
            &mut handle,
            access,
            &attributes,
            &mut result,
            ptr::null(),
            FILE_ATTRIBUTE_NORMAL,
            share,
            disposition,
            FILE_OPEN_REPARSE_POINT | FILE_NON_DIRECTORY_FILE | FILE_SYNCHRONOUS_IO_NONALERT,
            ptr::null(),
            0,
        )
    };
    if status < 0 {
        return Err(match status {
            STATUS_FILE_IS_A_DIRECTORY | STATUS_REPARSE_POINT_ENCOUNTERED => Status::InvalidPath,
            STATUS_OBJECT_NAME_COLLISION => Status::AlreadyExists,
            _ => {
                match io::Error::from_raw_os_error(unsafe { RtlNtStatusToDosError(status) } as i32)
                    .kind()
                {
                    io::ErrorKind::NotFound => Status::NotFound,
                    io::ErrorKind::PermissionDenied => Status::AccessDenied,
                    _ => Status::Io,
                }
            }
        });
    }
    if handle.is_null() || handle == INVALID_HANDLE_VALUE {
        return Err(Status::Io);
    }
    let file = unsafe { File::from_raw_handle(handle) };
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
        return Err(Status::Io);
    }
    if info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 || info.nNumberOfLinks != 1 {
        return Err(Status::InvalidPath);
    }
    Ok(file)
}
