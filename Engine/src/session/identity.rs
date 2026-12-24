use std::{
    fmt,
    fs::File,
    io::{self, Seek},
};

use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error};

use crate::digest::Digest;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct InstallationId(u128);

impl InstallationId {
    const TEXT_LENGTH: usize = 36;
    const HYPHENS: [usize; 4] = [8, 13, 18, 23];

    pub fn parse(text: &str) -> Option<Self> {
        if text.len() != Self::TEXT_LENGTH {
            return None;
        }
        let mut value = 0;
        for (position, character) in text.char_indices() {
            if Self::HYPHENS.contains(&position) {
                if character != '-' {
                    return None;
                }
            } else {
                value = value << 4 | u128::from(character.to_digit(16)?);
            }
        }
        (value != 0).then_some(Self(value))
    }
}

impl fmt::Display for InstallationId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let value = self.0;
        write!(
            formatter,
            "{:08x}-{:04x}-{:04x}-{:04x}-{:012x}",
            value >> 96,
            value >> 80 & 0xffff,
            value >> 64 & 0xffff,
            value >> 48 & 0xffff,
            value & 0xffff_ffff_ffff
        )
    }
}

impl fmt::Debug for InstallationId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, formatter)
    }
}

impl Serialize for InstallationId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for InstallationId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        Self::parse(&text).ok_or_else(|| D::Error::custom("expected an installation GUID"))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Build {
    #[serde(
        serialize_with = "serialize_digest",
        deserialize_with = "deserialize_digest"
    )]
    pub sha256: Digest,
    pub size: u64,
}

impl Build {
    pub fn of(file: &mut File) -> io::Result<Self> {
        file.rewind()?;
        let (sha256, size) = Digest::of_reader(&mut *file)?;
        file.rewind()?;
        Ok(Self { sha256, size })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum BuildChange {
    First,
    Unchanged,
    Updated { previous: Build },
}

fn serialize_digest<S: Serializer>(digest: &Digest, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.collect_str(digest)
}

fn deserialize_digest<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Digest, D::Error> {
    let text = String::deserialize(deserializer)?;
    Digest::parse(&text).ok_or_else(|| D::Error::custom("expected a lowercase SHA-256 digest"))
}
