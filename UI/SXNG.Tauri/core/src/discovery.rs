use crate::catalog::{Artwork, GameInstallation, paths_equal};
use crate::storage::Result;
use chrono::Utc;
use std::collections::VecDeque;
use std::fs::{self, File, Metadata};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Component, Path, PathBuf};
use uuid::Uuid;

const MAX_DEPTH: usize = 3;
const MAX_DIRECTORIES: usize = 2000;
const MAX_XML: u64 = 1024 * 1024;

#[derive(Default)]
struct Manifest {
    title: Option<String>,
    title_id: Option<String>,
    version: Option<String>,
    tiles: Vec<String>,
    landscape: Option<String>,
    executables: Vec<String>,
}

fn reparse(metadata: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        metadata.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    metadata.file_type().is_symlink()
}

fn extension(path: &Path, expected: &str) -> bool {
    path.extension()
        .and_then(|value| value.to_str())
        .is_some_and(|value| value.eq_ignore_ascii_case(expected))
}

fn resolve_member(root: &Path, relative: &str) -> Option<PathBuf> {
    if relative.contains(':') || Path::new(relative).is_absolute() {
        return None;
    }
    let mut components = Vec::new();
    for component in Path::new(relative).components() {
        match component {
            Component::Normal(value) => components.push(value),
            Component::CurDir => {}
            Component::ParentDir => {
                components.pop()?;
            }
            _ => return None,
        }
    }
    if components.is_empty() {
        return None;
    }
    let mut path = root.to_path_buf();
    for part in components {
        path.push(part);
        if reparse(&fs::symlink_metadata(&path).ok()?) {
            return None;
        }
    }
    path.is_file().then_some(path)
}

fn member_image(root: &Path, relative: &str) -> Option<PathBuf> {
    let path = resolve_member(root, relative)?;
    ["png", "jpg", "jpeg", "webp"]
        .iter()
        .any(|value| extension(&path, value))
        .then_some(path)
}

fn xml_text(bytes: &[u8]) -> Option<String> {
    if bytes.starts_with(&[0xff, 0xfe]) || bytes.starts_with(&[0xfe, 0xff]) {
        let little = bytes[0] == 0xff;
        let (chunks, remainder) = bytes[2..].as_chunks::<2>();
        if !remainder.is_empty() {
            return None;
        }
        let units: Vec<_> = chunks
            .iter()
            .map(|pair| {
                if little {
                    u16::from_le_bytes(*pair)
                } else {
                    u16::from_be_bytes(*pair)
                }
            })
            .collect();
        return String::from_utf16(&units).ok();
    }
    let bytes = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(bytes);
    std::str::from_utf8(bytes).ok().map(str::to_owned)
}

fn manifest(root: &Path) -> Option<Manifest> {
    let path = resolve_member(root, "MicrosoftGame.config")?;
    let mut data = Vec::new();
    File::open(path)
        .ok()?
        .take(MAX_XML + 1)
        .read_to_end(&mut data)
        .ok()?;
    if data.len() as u64 > MAX_XML {
        return None;
    }
    let xml = xml_text(&data)?;
    let document = roxmltree::Document::parse(&xml).ok()?;
    let game = document.root_element();
    if game.tag_name().name() != "Game" {
        return None;
    }
    let child = |name| game.children().find(|node| node.has_tag_name(name));
    let value = |text: Option<&str>| {
        text.map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_owned)
    };
    let visuals = child("ShellVisuals");
    let visual = |name| value(visuals.and_then(|node| node.attribute(name)));
    Some(Manifest {
        title: visual("DefaultDisplayName")
            .filter(|title| !title.to_ascii_lowercase().starts_with("ms-resource:")),
        title_id: value(child("TitleId").and_then(|node| node.text())),
        version: value(child("Identity").and_then(|node| node.attribute("Version"))),
        tiles: [
            "Square480x480Logo",
            "Square150x150Logo",
            "StoreLogo",
            "Square44x44Logo",
        ]
        .into_iter()
        .filter_map(visual)
        .collect(),
        landscape: visual("SplashScreenImage"),
        executables: child("ExecutableList")
            .into_iter()
            .flat_map(|node| node.children())
            .filter(|node| node.has_tag_name("Executable"))
            .filter_map(|node| value(node.attribute("Name")))
            .collect(),
    })
}

fn find_manifest(executable: &Path) -> Option<(PathBuf, Manifest)> {
    let directory = executable.parent()?;
    for root in directory.ancestors().take(MAX_DEPTH + 1) {
        if let Some(manifest) = manifest(root)
            && manifest.executables.iter().any(|name| {
                resolve_member(root, name)
                    .is_some_and(|candidate| paths_equal(&candidate, executable))
            })
        {
            return Some((root.to_path_buf(), manifest));
        }
    }
    None
}

fn artwork(root: &Path, manifest: &Manifest) -> Artwork {
    Artwork {
        tile_path: manifest
            .tiles
            .iter()
            .find_map(|name| member_image(root, name)),
        landscape_path: manifest
            .landscape
            .as_deref()
            .and_then(|name| member_image(root, name)),
    }
}

pub(crate) fn verified_artwork(executable: &Path) -> Option<Artwork> {
    let (root, manifest) = find_manifest(executable)?;
    Some(artwork(&root, &manifest))
}

pub(crate) fn upgrade_artwork(mut game: GameInstallation) -> GameInstallation {
    if game.artwork.is_none()
        && let Some(found) = verified_artwork(&game.executable_path)
    {
        game.artwork = Some(found);
        game.artwork_path = None;
    }
    game
}

fn pe_amd64_exe(path: &Path) -> bool {
    fn check(mut file: File) -> Option<()> {
        let len = file.metadata().ok()?.len();
        let mut dos = [0; 64];
        file.read_exact(&mut dos).ok()?;
        if &dos[..2] != b"MZ" {
            return None;
        }
        let offset = u32::from_le_bytes(dos[60..64].try_into().ok()?) as u64;
        if offset < 64 || offset.checked_add(26)? > len {
            return None;
        }
        file.seek(SeekFrom::Start(offset)).ok()?;
        let mut header = [0; 26];
        file.read_exact(&mut header).ok()?;
        let machine = u16::from_le_bytes(header[4..6].try_into().ok()?);
        let optional_size = u16::from_le_bytes(header[20..22].try_into().ok()?) as u64;
        let flags = u16::from_le_bytes(header[22..24].try_into().ok()?);
        let sections = u16::from_le_bytes(header[6..8].try_into().ok()?) as u64;
        let magic = u16::from_le_bytes(header[24..26].try_into().ok()?);
        (&header[..4] == b"PE\0\0"
            && machine == 0x8664
            && magic == 0x20b
            && flags & 2 != 0
            && flags & 0x2000 == 0
            && optional_size >= 112
            && sections > 0
            && offset.checked_add(24 + optional_size + sections * 40)? <= len)
            .then_some(())
    }
    extension(path, "exe") && File::open(path).ok().and_then(check).is_some()
}

fn candidate(
    executable: PathBuf,
    root: &Path,
    manifest: Option<&Manifest>,
) -> Option<GameInstallation> {
    if !pe_amd64_exe(&executable) {
        return None;
    }
    let title = manifest
        .and_then(|entry| entry.title.clone())
        .or_else(|| {
            root.file_name()
                .and_then(|name| name.to_str())
                .map(str::to_owned)
        })
        .or_else(|| {
            executable
                .file_stem()
                .and_then(|name| name.to_str())
                .map(str::to_owned)
        })?;
    Some(GameInstallation {
        id: Uuid::new_v4(),
        title,
        executable_path: executable,
        title_id: manifest.and_then(|entry| entry.title_id.clone()),
        version: manifest.and_then(|entry| entry.version.clone()),
        artwork_path: None,
        imported_at: Utc::now().to_rfc3339(),
        is_favorite: false,
        is_trusted: false,
        artwork: Some(
            manifest
                .map(|entry| artwork(root, entry))
                .unwrap_or_default(),
        ),
    })
}

pub(crate) fn discover(path: &Path) -> Result<(Vec<GameInstallation>, usize)> {
    let input = std::path::absolute(path)?;
    let metadata = fs::symlink_metadata(&input)?;
    if reparse(&metadata) {
        return Ok((Vec::new(), 0));
    }
    if !metadata.is_dir() {
        let game = match find_manifest(&input) {
            Some((root, manifest)) => candidate(input, &root, Some(&manifest)),
            None => {
                let root = input.parent().unwrap_or(&input).to_path_buf();
                candidate(input, &root, None)
            }
        };
        return Ok((game.into_iter().collect(), 0));
    }
    let mut queue = VecDeque::from([(input, 0)]);
    let mut games = Vec::new();
    let mut visited = 0;
    let mut skipped = 0;
    while let Some((directory, depth)) = queue.pop_front() {
        visited += 1;
        if let Some(manifest) = manifest(&directory) {
            games.extend(
                manifest
                    .executables
                    .iter()
                    .filter_map(|name| resolve_member(&directory, name))
                    .filter_map(|path| candidate(path, &directory, Some(&manifest))),
            );
        }
        if depth >= MAX_DEPTH {
            continue;
        }
        let entries = match fs::read_dir(&directory) {
            Ok(entries) => entries,
            Err(error) if depth == 0 => return Err(error.into()),
            Err(_) => {
                skipped += 1;
                continue;
            }
        };
        for entry in entries {
            if visited + queue.len() >= MAX_DIRECTORIES {
                skipped += 1;
                break;
            }
            let Ok(entry) = entry else {
                skipped += 1;
                continue;
            };
            let Ok(metadata) = fs::symlink_metadata(entry.path()) else {
                skipped += 1;
                continue;
            };
            if metadata.is_dir() && !reparse(&metadata) {
                queue.push_back((entry.path(), depth + 1));
            }
        }
    }
    Ok((games, skipped))
}
