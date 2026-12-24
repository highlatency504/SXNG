use std::fmt;

use crate::SaveError;

pub const MAX_NAME_BYTES: usize = 64;
const DIRECTORY_PREFIX: &str = "c-";

#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct ContainerName(String);

impl ContainerName {
    pub fn new(name: &str) -> Result<Self, SaveError> {
        validate(name).map(|()| Self(name.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub(crate) fn directory(&self) -> String {
        let mut directory = DIRECTORY_PREFIX.to_owned();
        for byte in self.0.bytes() {
            if byte.is_ascii_lowercase() || byte.is_ascii_digit() || b"-_".contains(&byte) {
                directory.push(char::from(byte));
            } else {
                directory.push_str(&format!("%{byte:02x}"));
            }
        }
        directory
    }

    pub(crate) fn from_directory(directory: &str) -> Option<Self> {
        let mut encoded = directory.strip_prefix(DIRECTORY_PREFIX)?.bytes();
        let mut name = Vec::new();
        while let Some(byte) = encoded.next() {
            name.push(if byte == b'%' {
                let high = char::from(encoded.next()?).to_digit(16)?;
                let low = char::from(encoded.next()?).to_digit(16)?;
                (high * 16 + low) as u8
            } else {
                byte
            });
        }
        let name = Self::new(std::str::from_utf8(&name).ok()?).ok()?;
        (name.directory() == directory).then_some(name)
    }
}

impl fmt::Display for ContainerName {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        output.write_str(&self.0)
    }
}

pub(crate) fn validate(name: &str) -> Result<(), SaveError> {
    if name.is_empty() || name.len() > MAX_NAME_BYTES || name.contains('\0') {
        return Err(SaveError::Name);
    }
    Ok(())
}
