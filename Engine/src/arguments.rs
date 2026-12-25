use std::{ffi::OsString, path::PathBuf};

pub(crate) enum Command {
    Inspect {
        image: PathBuf,
    },
    Link {
        image: PathBuf,
    },
    Session {
        image: PathBuf,
        installation: Installation,
    },
    Run {
        image: PathBuf,
        state: State,
        trace: bool,
    },
}

pub(crate) enum State {
    Directory(PathBuf),
    Installation(Installation),
}

pub(crate) struct Installation {
    pub(crate) data_dir: PathBuf,
    pub(crate) id: String,
    pub(crate) settings: Vec<String>,
    pub(crate) input_profile: Option<PathBuf>,
}

#[derive(Default)]
struct Options {
    state_dir: Option<PathBuf>,
    data_dir: Option<PathBuf>,
    installation: Option<String>,
    settings: Vec<String>,
    input_profile: Option<PathBuf>,
    trace: bool,
}

impl Command {
    pub(crate) fn parse(mut arguments: impl Iterator<Item = OsString>) -> Option<Self> {
        let operation = arguments.next()?;
        let image = PathBuf::from(filled(arguments.next()?)?);
        let options = Options::parse(arguments)?;
        match operation.to_str()? {
            "inspect" if options.is_empty() => Some(Self::Inspect { image }),
            "link" if options.is_empty() => Some(Self::Link { image }),
            "session" if options.state_dir.is_none() && !options.trace => Some(Self::Session {
                image,
                installation: options.installation()?,
            }),
            "run" => {
                let trace = options.trace;
                let state = if options.state_dir.is_some() {
                    State::Directory(options.directory()?)
                } else {
                    State::Installation(options.installation()?)
                };
                Some(Self::Run {
                    image,
                    state,
                    trace,
                })
            }
            _ => None,
        }
    }
}

impl Options {
    fn parse(mut arguments: impl Iterator<Item = OsString>) -> Option<Self> {
        let mut options = Self::default();
        while let Some(flag) = arguments.next() {
            match flag.to_str()? {
                "--trace" if !options.trace => options.trace = true,
                "--set" => options.settings.push(arguments.next()?.into_string().ok()?),
                "--state-dir" => assign(&mut options.state_dir, filled(arguments.next()?)?.into())?,
                "--data-dir" => assign(&mut options.data_dir, filled(arguments.next()?)?.into())?,
                "--installation" => assign(
                    &mut options.installation,
                    arguments.next()?.into_string().ok()?,
                )?,
                "--input-profile" => assign(
                    &mut options.input_profile,
                    filled(arguments.next()?)?.into(),
                )?,
                _ => return None,
            }
        }
        Some(options)
    }

    fn is_empty(&self) -> bool {
        self.state_dir.is_none()
            && self.data_dir.is_none()
            && self.installation.is_none()
            && self.settings.is_empty()
            && self.input_profile.is_none()
            && !self.trace
    }

    fn directory(self) -> Option<PathBuf> {
        let exclusive = self.data_dir.is_none()
            && self.installation.is_none()
            && self.settings.is_empty()
            && self.input_profile.is_none();
        self.state_dir.filter(|_| exclusive)
    }

    fn installation(self) -> Option<Installation> {
        Some(Installation {
            data_dir: self.data_dir?,
            id: self.installation?,
            settings: self.settings,
            input_profile: self.input_profile,
        })
    }
}

fn filled(value: OsString) -> Option<OsString> {
    (!value.is_empty()).then_some(value)
}

fn assign<T>(slot: &mut Option<T>, value: T) -> Option<()> {
    slot.replace(value).is_none().then_some(())
}
