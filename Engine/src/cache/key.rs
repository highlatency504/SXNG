use std::{error, fmt, io};

use crate::digest::{Digest, Hasher};

const SCHEME: &[u8] = b"sxng.cache.key.1";
const MAX_DOMAIN_LENGTH: usize = 32;
const RESERVED_DOMAINS: [&str; 5] = [super::STAGING, "con", "prn", "aux", "nul"];

#[derive(Clone, Copy)]
enum Field {
    Scheme = 0,
    Domain = 1,
    FormatVersion = 2,
    Input = 3,
    Build = 4,
    OptionName = 5,
    OptionValue = 6,
}

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct CacheKey {
    domain: String,
    digest: Digest,
}

impl CacheKey {
    pub fn builder(domain: &str, format_version: u32) -> KeyBuilder {
        KeyBuilder {
            domain: domain.to_owned(),
            format_version,
            inputs: Vec::new(),
            builds: Vec::new(),
            options: Vec::new(),
        }
    }

    pub fn digest(&self) -> &Digest {
        &self.digest
    }

    pub fn domain(&self) -> &str {
        &self.domain
    }
}

pub struct KeyBuilder {
    domain: String,
    format_version: u32,
    inputs: Vec<Digest>,
    builds: Vec<Digest>,
    options: Vec<(String, Vec<u8>)>,
}

impl KeyBuilder {
    pub fn input(mut self, input: Digest) -> Self {
        self.inputs.push(input);
        self
    }

    pub fn build(mut self, build: Digest) -> Self {
        self.builds.push(build);
        self
    }

    pub fn option(mut self, name: &str, value: &[u8]) -> Self {
        self.options.push((name.to_owned(), value.to_owned()));
        self
    }

    pub fn finish(mut self) -> Result<CacheKey, KeyError> {
        if !valid_domain(&self.domain) {
            return Err(KeyError::InvalidDomain);
        }
        let input = match self.inputs[..] {
            [] => return Err(KeyError::MissingInput),
            [input] => input,
            _ => return Err(KeyError::RepeatedInput),
        };
        if self.builds.len() > 1 {
            return Err(KeyError::RepeatedBuild);
        }
        self.options.sort();
        if let Some(pair) = self.options.windows(2).find(|pair| pair[0].0 == pair[1].0) {
            return Err(KeyError::RepeatedOption(pair[0].0.clone()));
        }
        let digest = self.hash(&input).map_err(KeyError::Hash)?;
        Ok(CacheKey {
            domain: self.domain,
            digest,
        })
    }

    fn hash(&self, input: &Digest) -> io::Result<Digest> {
        let mut hasher = Hasher::new()?;
        write_field(&mut hasher, Field::Scheme, SCHEME)?;
        write_field(&mut hasher, Field::Domain, self.domain.as_bytes())?;
        write_field(
            &mut hasher,
            Field::FormatVersion,
            &self.format_version.to_le_bytes(),
        )?;
        write_field(&mut hasher, Field::Input, input.as_bytes())?;
        for build in &self.builds {
            write_field(&mut hasher, Field::Build, build.as_bytes())?;
        }
        for (name, value) in &self.options {
            write_field(&mut hasher, Field::OptionName, name.as_bytes())?;
            write_field(&mut hasher, Field::OptionValue, value)?;
        }
        hasher.finish()
    }
}

#[derive(Debug)]
pub enum KeyError {
    InvalidDomain,
    MissingInput,
    RepeatedInput,
    RepeatedBuild,
    RepeatedOption(String),
    Hash(io::Error),
}

impl fmt::Display for KeyError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidDomain => formatter.write_str("invalid cache domain"),
            Self::MissingInput => formatter.write_str("cache key has no input"),
            Self::RepeatedInput => formatter.write_str("cache key input is repeated"),
            Self::RepeatedBuild => formatter.write_str("cache key build is repeated"),
            Self::RepeatedOption(name) => {
                write!(formatter, "cache key option is repeated: {name}")
            }
            Self::Hash(error) => write!(formatter, "cache key could not be hashed: {error}"),
        }
    }
}

impl error::Error for KeyError {
    fn source(&self) -> Option<&(dyn error::Error + 'static)> {
        match self {
            Self::Hash(error) => Some(error),
            _ => None,
        }
    }
}

fn write_field(hasher: &mut Hasher, field: Field, bytes: &[u8]) -> io::Result<()> {
    hasher.update(&[field as u8])?;
    hasher.update(&(bytes.len() as u64).to_le_bytes())?;
    hasher.update(bytes)
}

fn valid_domain(domain: &str) -> bool {
    let bytes = domain.as_bytes();
    let lowercase_alphanumeric = |byte: &u8| byte.is_ascii_lowercase() || byte.is_ascii_digit();
    let numbered_device = bytes.len() == 4
        && bytes[3].is_ascii_digit()
        && (bytes.starts_with(b"com") || bytes.starts_with(b"lpt"));
    bytes.len() <= MAX_DOMAIN_LENGTH
        && bytes.first().is_some_and(lowercase_alphanumeric)
        && bytes
            .iter()
            .all(|byte| lowercase_alphanumeric(byte) || *byte == b'-')
        && !RESERVED_DOMAINS.contains(&domain)
        && !numbered_device
}
