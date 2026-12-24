use std::{
    collections::{HashSet, VecDeque},
    env,
    ffi::OsStr,
    fs::File,
    io,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
    ptr,
};

use serde::Serialize;
use sxng_engine::pe::{self, ImageKind, InspectError, Symbol};
use windows_sys::Win32::{Foundation::MAX_PATH, System::LibraryLoader::SetDllDirectoryW};

const SEM_FAILCRITICALERRORS: u32 = 1;
const MAX_MODULES: usize = 1024;
const LISTED_PROBLEMS: usize = 16;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetErrorMode() -> u32;
    fn SetErrorMode(mode: u32) -> u32;
    fn GetSystemDirectoryW(buffer: *mut u16, length: u32) -> u32;
    fn GetWindowsDirectoryW(buffer: *mut u16, length: u32) -> u32;
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Source {
    Application,
    Compatibility,
    System,
    Environment,
    ApiSet,
    Missing,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LinkedModule {
    name: String,
    imported_by: String,
    source: Source,
    delayed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    unreadable: Option<String>,
    missing_symbols: Vec<String>,
}

impl LinkedModule {
    fn problem(&self) -> Option<String> {
        let Self {
            name, imported_by, ..
        } = self;
        if self.source == Source::Missing {
            return Some(format!("{name} required by {imported_by} was not found"));
        }
        if let Some(reason) = &self.unreadable {
            return Some(format!(
                "{name} required by {imported_by} is not usable: {reason}"
            ));
        }
        (!self.missing_symbols.is_empty()).then(|| {
            format!(
                "{name} does not export {} required by {imported_by}",
                self.missing_symbols.join(", ")
            )
        })
    }
}

pub(crate) fn directory() -> io::Result<PathBuf> {
    let runner = env::current_exe()?;
    runner
        .parent()
        .map(Path::to_owned)
        .ok_or_else(|| io::ErrorKind::NotFound.into())
}

pub(super) fn report_load_errors_to_caller() {
    unsafe { SetErrorMode(GetErrorMode() | SEM_FAILCRITICALERRORS) };
}

pub(super) struct InheritedDirectory;

impl InheritedDirectory {
    pub(super) fn set(directory: &Path) -> io::Result<Self> {
        let directory = wide(directory.as_os_str());
        if unsafe { SetDllDirectoryW(directory.as_ptr()) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self)
    }
}

impl Drop for InheritedDirectory {
    fn drop(&mut self) {
        unsafe { SetDllDirectoryW(ptr::null()) };
    }
}

pub(super) fn wide(text: &OsStr) -> Vec<u16> {
    text.encode_wide().chain([0]).collect()
}

pub(super) fn explain(path: &Path, kind: ImageKind) -> String {
    let linked = match link(path, kind) {
        Ok(linked) => linked,
        Err(error) => return format!("its imports could not be read: {error}"),
    };
    let problems: Vec<_> = linked
        .iter()
        .filter(|module| !module.delayed)
        .filter_map(LinkedModule::problem)
        .collect();
    if problems.is_empty() {
        return "no missing import was identified".to_owned();
    }
    let mut message = problems[..problems.len().min(LISTED_PROBLEMS)].join("; ");
    if problems.len() > LISTED_PROBLEMS {
        message.push_str(&format!("; and {} more", problems.len() - LISTED_PROBLEMS));
    }
    message
}

pub(super) fn link(path: &Path, kind: ImageKind) -> Result<Vec<LinkedModule>, InspectError> {
    let search = Search::new(path, kind).map_err(|cause| InspectError::Io {
        phase: "modules",
        cause,
    })?;
    let mut linked = Vec::new();
    let mut visited = HashSet::new();
    let mut pending = VecDeque::from([(path.to_owned(), file_name(path), false)]);
    let mut root = true;
    while let Some((path, importer, deferred)) = pending.pop_front() {
        let imported = match open(&path).and_then(pe::imported_modules) {
            Ok(imported) => imported,
            Err(error) if root => return Err(error),
            Err(_) => continue,
        };
        root = false;
        for module in imported {
            if linked.len() == MAX_MODULES {
                return Err(InspectError::Invalid {
                    phase: "modules",
                    reason: "module graph exceeds the limit",
                });
            }
            let delayed = deferred || module.delayed;
            let (source, location) = search.find(&module.name);
            let exported = location
                .as_deref()
                .map(|location| open(location).and_then(pe::exported_symbols));
            let (unreadable, missing_symbols) = match exported {
                Some(Ok(exported)) => (None, absent(&module.symbols, &exported)),
                Some(Err(error)) => (Some(error.to_string()), Vec::new()),
                None => (None, Vec::new()),
            };
            if let Some(location) = location
                && matches!(source, Source::Application | Source::Compatibility)
                && visited.insert((module.name.to_ascii_lowercase(), delayed))
            {
                pending.push_back((location, module.name.clone(), delayed));
            }
            linked.push(LinkedModule {
                name: module.name,
                imported_by: importer.clone(),
                source,
                delayed,
                unreadable,
                missing_symbols,
            });
        }
    }
    Ok(linked)
}

struct Search {
    directories: Vec<(Source, PathBuf)>,
}

impl Search {
    fn new(image: &Path, kind: ImageKind) -> io::Result<Self> {
        let mut directories = vec![
            (Source::Compatibility, directory()?),
            (Source::System, host_directory(GetSystemDirectoryW)?),
        ];
        if kind == ImageKind::Executable {
            if let Some(application) = image.parent() {
                directories.insert(0, (Source::Application, application.to_owned()));
            }
            directories.push((Source::System, host_directory(GetWindowsDirectoryW)?));
            let inherited = env::var_os("PATH").unwrap_or_default();
            directories.extend(
                env::split_paths(&inherited)
                    .filter(|directory| directory.is_absolute())
                    .map(|directory| (Source::Environment, directory)),
            );
        }
        Ok(Self { directories })
    }

    fn find(&self, name: &str) -> (Source, Option<PathBuf>) {
        let lowercase = name.to_ascii_lowercase();
        if lowercase.starts_with("api-") || lowercase.starts_with("ext-") {
            return (Source::ApiSet, None);
        }
        if name.contains(['\\', '/', ':']) {
            return (Source::Missing, None);
        }
        let name = if name.contains('.') {
            name.to_owned()
        } else {
            format!("{name}.dll")
        };
        self.directories
            .iter()
            .map(|(source, directory)| (*source, directory.join(&name)))
            .find(|(_, location)| location.is_file())
            .map_or((Source::Missing, None), |(source, location)| {
                (source, Some(location))
            })
    }
}

fn absent(required: &[Symbol], exported: &HashSet<Symbol>) -> Vec<String> {
    required
        .iter()
        .filter(|symbol| !exported.contains(symbol))
        .map(Symbol::to_string)
        .collect()
}

fn open(path: &Path) -> Result<File, InspectError> {
    File::open(path).map_err(|cause| InspectError::Io {
        phase: "open",
        cause,
    })
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

fn host_directory(query: unsafe extern "system" fn(*mut u16, u32) -> u32) -> io::Result<PathBuf> {
    let mut buffer = [0; MAX_PATH as usize];
    let length = unsafe { query(buffer.as_mut_ptr(), MAX_PATH) } as usize;
    if length == 0 || length >= buffer.len() {
        return Err(io::Error::last_os_error());
    }
    Ok(std::ffi::OsString::from_wide(&buffer[..length]).into())
}
