use crate::storage::{LauncherError, Result, lock, read, write};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;
use uuid::Uuid;

const DOCUMENT: &str = "launcher-title-profiles.json";

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum CacheMode {
    ReadWrite,
    ReadOnly,
    Off,
}

impl CacheMode {
    pub(crate) fn argument(self) -> &'static str {
        match self {
            Self::ReadWrite => "cacheMode=readWrite",
            Self::ReadOnly => "cacheMode=readOnly",
            Self::Off => "cacheMode=off",
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct TitleProfile {
    pub cache_mode: Option<CacheMode>,
    pub session_timeout_ms: Option<u64>,
}

impl TitleProfile {
    fn validate(&self) -> Result<()> {
        if self
            .session_timeout_ms
            .is_some_and(|value| !(1000..=600000).contains(&value))
        {
            return Err(LauncherError(
                "Session timeout must be between 1000 and 600000 milliseconds.".into(),
            ));
        }
        Ok(())
    }

    pub(crate) fn arguments(&self) -> Vec<String> {
        let mut arguments = Vec::new();
        if let Some(mode) = self.cache_mode {
            arguments.extend(["--set".into(), mode.argument().into()]);
        }
        if let Some(timeout) = self.session_timeout_ms {
            arguments.extend(["--set".into(), format!("sessionTimeoutMs={timeout}")]);
        }
        arguments
    }
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Document {
    schema_version: u32,
    profiles: BTreeMap<Uuid, TitleProfile>,
}

pub struct TitleProfiles {
    root: PathBuf,
}

impl TitleProfiles {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn get(&self, id: Uuid) -> Result<TitleProfile> {
        Ok(self.load()?.profiles.remove(&id).unwrap_or_default())
    }

    pub fn save(&self, id: Uuid, profile: TitleProfile) -> Result<TitleProfile> {
        if id.is_nil() {
            return Err(LauncherError("Invalid installation identity.".into()));
        }
        profile.validate()?;
        let _gate = lock(&self.root, "launcher-title-profiles.lock")?;
        let mut document = self.load()?;
        if profile == TitleProfile::default() {
            document.profiles.remove(&id);
        } else {
            document.profiles.insert(id, profile.clone());
        }
        write(&self.root, DOCUMENT, &document)?;
        Ok(profile)
    }

    fn load(&self) -> Result<Document> {
        let document = read::<Document>(&self.root.join(DOCUMENT))?.unwrap_or(Document {
            schema_version: 1,
            profiles: BTreeMap::new(),
        });
        if document.schema_version != 1 {
            return Err(LauncherError("Unsupported title profile schema.".into()));
        }
        for (id, profile) in &document.profiles {
            if id.is_nil() {
                return Err(LauncherError("Invalid installation identity.".into()));
            }
            profile.validate()?;
        }
        Ok(document)
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EffectiveValue<T> {
    pub value: T,
    pub origin: String,
    pub fallback: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EffectiveProfile {
    pub cache_mode: EffectiveValue<CacheMode>,
    pub session_timeout_ms: EffectiveValue<u64>,
    pub ignored: Vec<String>,
}
