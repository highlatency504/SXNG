use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
};

use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Map, Value};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
};

const SCHEMA_VERSION: u32 = 1;
const VERSION_KEY: &str = "schemaVersion";
const MAX_BYTES: u64 = 64 * 1024;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Versioned<'a, T> {
    schema_version: u32,
    #[serde(flatten)]
    body: &'a T,
}

pub(super) fn load<T: DeserializeOwned>(path: &Path) -> Result<Option<T>, String> {
    let bytes = match read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("could not read the document: {error}")),
    };
    let mut fields: Map<String, Value> = serde_json::from_slice(&bytes)
        .map_err(|error| format!("expected a JSON object: {error}"))?;
    let version = fields
        .remove(VERSION_KEY)
        .as_ref()
        .and_then(Value::as_u64)
        .ok_or_else(|| format!("expected an integer {VERSION_KEY}"))?;
    if version != u64::from(SCHEMA_VERSION) {
        return Err(format!("unsupported {VERSION_KEY} {version}"));
    }
    serde_json::from_value(Value::Object(fields))
        .map(Some)
        .map_err(|error| error.to_string())
}

pub(super) fn publish<T: Serialize>(path: &Path, body: &T) -> io::Result<()> {
    let bytes = serde_json::to_vec_pretty(&Versioned {
        schema_version: SCHEMA_VERSION,
        body,
    })?;
    let staging = path.with_added_extension("tmp");
    match fs::remove_file(&staging) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    let published = write_new(&staging, &bytes).and_then(|()| fs::rename(&staging, path));
    if published.is_err() {
        let _ = fs::remove_file(&staging);
    }
    published
}

pub(super) fn reject_reparse_point(file: &File) -> io::Result<()> {
    if file.metadata()?.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "reparse points are not allowed here",
        ));
    }
    Ok(())
}

fn read(path: &Path) -> io::Result<Vec<u8>> {
    let file = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    reject_reparse_point(&file)?;
    let mut bytes = Vec::new();
    file.take(MAX_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::FileTooLarge,
            format!("it exceeds {MAX_BYTES} bytes"),
        ));
    }
    Ok(bytes)
}

fn write_new(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = File::create_new(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}
