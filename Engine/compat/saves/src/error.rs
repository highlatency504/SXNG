use std::{
    fmt, io,
    path::{Path, PathBuf},
};

#[derive(Debug)]
pub enum SaveError {
    Busy,
    Name,
    Limit(&'static str),
    Damaged { revision: u64 },
    Unsupported { revision: u64, version: u32 },
    Io { path: PathBuf, cause: io::Error },
}

impl SaveError {
    pub(crate) fn at(path: &Path) -> impl FnOnce(io::Error) -> Self {
        move |cause| Self::Io {
            path: path.to_owned(),
            cause,
        }
    }
}

impl fmt::Display for SaveError {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Busy => output.write_str("another session owns the save store"),
            Self::Name => output.write_str("invalid save name"),
            Self::Limit(limit) => write!(output, "save limit exceeded: {limit}"),
            Self::Damaged { revision } => {
                write!(output, "no intact revision remains; newest is {revision}")
            }
            Self::Unsupported { revision, version } => {
                write!(
                    output,
                    "revision {revision} uses unsupported format {version}"
                )
            }
            Self::Io { path, cause } => write!(output, "{}: {cause}", path.display()),
        }
    }
}

impl std::error::Error for SaveError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { cause, .. } => Some(cause),
            _ => None,
        }
    }
}
