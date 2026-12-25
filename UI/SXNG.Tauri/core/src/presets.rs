use crate::storage::{LauncherError, Result, lock, read, write};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::collections::BTreeMap;
use std::fs::File;
use std::io::Read;
use std::marker::PhantomData;
use std::path::{Path, PathBuf};
use uuid::Uuid;

const SCHEMA: u32 = 1;
const NAME_LIMIT: usize = 40;
const PRESET_LIMIT: usize = 64;
const SHARED_FILE_LIMIT: u64 = 64 * 1024;

pub const BASE_PRESET: Uuid = Uuid::from_u128(1);

pub trait PresetSettings: Clone + Default + Serialize + DeserializeOwned {
    const DOCUMENT: &'static str;
    const LOCK: &'static str;
    const FORMAT: &'static str;

    fn validate(&self) -> Result<()>;
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Preset<T> {
    pub id: Uuid,
    pub name: String,
    pub settings: T,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PresetState<T> {
    schema_version: u32,
    pub default_preset: Uuid,
    pub presets: Vec<Preset<T>>,
    pub assignments: BTreeMap<Uuid, Uuid>,
}

impl<T: PresetSettings> PresetState<T> {
    fn new() -> Self {
        Self {
            schema_version: SCHEMA,
            default_preset: BASE_PRESET,
            presets: vec![Preset {
                id: BASE_PRESET,
                name: "Default".into(),
                settings: T::default(),
            }],
            assignments: BTreeMap::new(),
        }
    }

    pub fn preset(&self, id: Uuid) -> Option<&Preset<T>> {
        self.presets.iter().find(|preset| preset.id == id)
    }

    pub fn for_installation(&self, installation: Uuid) -> T {
        self.assignments
            .get(&installation)
            .and_then(|id| self.preset(*id))
            .or_else(|| self.preset(self.default_preset))
            .map(|preset| preset.settings.clone())
            .unwrap_or_default()
    }

    fn validate(&self) -> Result<()> {
        if self.schema_version != SCHEMA {
            return Err(LauncherError("Unsupported preset schema.".into()));
        }
        if self.presets.len() > PRESET_LIMIT {
            return Err(LauncherError(format!(
                "At most {PRESET_LIMIT} presets are supported."
            )));
        }
        for (index, preset) in self.presets.iter().enumerate() {
            if preset.id.is_nil()
                || self.presets[..index]
                    .iter()
                    .any(|other| other.id == preset.id)
            {
                return Err(LauncherError("Invalid preset identity.".into()));
            }
            valid_name(&preset.name)?;
            preset.settings.validate()?;
        }
        if self.preset(BASE_PRESET).is_none()
            || self.preset(self.default_preset).is_none()
            || self
                .assignments
                .iter()
                .any(|(installation, id)| installation.is_nil() || self.preset(*id).is_none())
        {
            return Err(LauncherError("A preset reference is invalid.".into()));
        }
        Ok(())
    }

    fn free_name(&self, name: &str) -> String {
        let taken = |candidate: &str| {
            self.presets
                .iter()
                .any(|preset| preset.name.to_lowercase() == candidate.to_lowercase())
        };
        if !taken(name) {
            return name.into();
        }
        (2..)
            .map(|index| {
                let suffix = format!(" {index}");
                let stem: String = name.chars().take(NAME_LIMIT - suffix.len()).collect();
                format!("{}{suffix}", stem.trim_end())
            })
            .find(|candidate| !taken(candidate))
            .expect("unbounded candidates")
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", tag = "type")]
pub enum PresetAction<T> {
    List,
    Create {
        name: String,
        settings: Option<T>,
    },
    Update {
        id: Uuid,
        settings: T,
    },
    Rename {
        id: Uuid,
        name: String,
    },
    Remove {
        id: Uuid,
    },
    SetDefault {
        id: Uuid,
    },
    Assign {
        installation: Uuid,
        id: Option<Uuid>,
    },
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SharedPreset<T> {
    format: String,
    version: u32,
    name: String,
    settings: T,
}

pub struct Presets<T> {
    root: PathBuf,
    settings: PhantomData<T>,
}

impl<T: PresetSettings> Presets<T> {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            settings: PhantomData,
        }
    }

    pub fn load(&self) -> Result<PresetState<T>> {
        let state =
            read::<PresetState<T>>(&self.root.join(T::DOCUMENT))?.unwrap_or_else(PresetState::new);
        state.validate()?;
        Ok(state)
    }

    pub fn apply(&self, action: PresetAction<T>) -> Result<PresetState<T>> {
        if let PresetAction::List = action {
            return self.load();
        }
        let _gate = lock(&self.root, T::LOCK)?;
        let mut state = self.load()?;
        match action {
            PresetAction::List => {}
            PresetAction::Create { name, settings } => {
                let name = valid_name(&name)?;
                state.presets.push(Preset {
                    id: Uuid::new_v4(),
                    name: state.free_name(name),
                    settings: settings.unwrap_or_default(),
                });
            }
            PresetAction::Update { id, settings } => entry(&mut state, id)?.settings = settings,
            PresetAction::Rename { id, name } => {
                if id == BASE_PRESET {
                    return Err(LauncherError("The base preset keeps its name.".into()));
                }
                let name = valid_name(&name)?.to_owned();
                if state.presets.iter().any(|preset| {
                    preset.id != id && preset.name.to_lowercase() == name.to_lowercase()
                }) {
                    return Err(LauncherError("Another preset uses that name.".into()));
                }
                entry(&mut state, id)?.name = name;
            }
            PresetAction::Remove { id } => {
                if id == BASE_PRESET {
                    return Err(LauncherError("The base preset cannot be removed.".into()));
                }
                entry(&mut state, id)?;
                state.presets.retain(|preset| preset.id != id);
                state.assignments.retain(|_, assigned| *assigned != id);
                if state.default_preset == id {
                    state.default_preset = BASE_PRESET;
                }
            }
            PresetAction::SetDefault { id } => {
                state.default_preset = entry(&mut state, id)?.id;
            }
            PresetAction::Assign { installation, id } => match id {
                Some(id) => {
                    state.assignments.insert(installation, id);
                }
                None => {
                    state.assignments.remove(&installation);
                }
            },
        }
        state.validate()?;
        write(&self.root, T::DOCUMENT, &state)?;
        Ok(state)
    }

    pub fn export(&self, id: Uuid, path: &Path) -> Result<()> {
        let state = self.load()?;
        let preset = state.preset(id).ok_or_else(missing)?;
        let directory = path
            .parent()
            .filter(|parent| parent.is_dir())
            .ok_or_else(|| LauncherError("The destination folder does not exist.".into()))?;
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| LauncherError("The destination name is invalid.".into()))?;
        write(
            directory,
            name,
            &SharedPreset {
                format: T::FORMAT.into(),
                version: SCHEMA,
                name: preset.name.clone(),
                settings: preset.settings.clone(),
            },
        )
    }

    pub fn import(&self, path: &Path) -> Result<PresetState<T>> {
        let mut bytes = Vec::new();
        File::open(path)?
            .take(SHARED_FILE_LIMIT + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() as u64 > SHARED_FILE_LIMIT {
            return Err(LauncherError("The preset file is too large.".into()));
        }
        let shared = serde_json::from_slice::<SharedPreset<T>>(&bytes)
            .ok()
            .filter(|shared| shared.format == T::FORMAT && shared.version == SCHEMA)
            .ok_or_else(|| LauncherError("The file is not a compatible preset.".into()))?;
        self.apply(PresetAction::Create {
            name: shared.name,
            settings: Some(shared.settings),
        })
    }
}

fn entry<T>(state: &mut PresetState<T>, id: Uuid) -> Result<&mut Preset<T>> {
    state
        .presets
        .iter_mut()
        .find(|preset| preset.id == id)
        .ok_or_else(missing)
}

fn missing() -> LauncherError {
    LauncherError("The preset no longer exists.".into())
}

fn valid_name(name: &str) -> Result<&str> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > NAME_LIMIT || name.chars().any(char::is_control) {
        return Err(LauncherError(format!(
            "A preset name needs 1 to {NAME_LIMIT} characters."
        )));
    }
    Ok(name)
}
