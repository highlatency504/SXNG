use std::{fmt, ops::RangeInclusive, path::Path, time::Duration};

use serde::{Deserialize, Serialize, Serializer};
use serde_json::{Map, Value};

use super::document;

const NO_TIMEOUT_MS: u64 = 0;
const TIMEOUT_MS: RangeInclusive<u64> = 1_000..=600_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum CacheMode {
    ReadWrite,
    ReadOnly,
    Off,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Origin {
    Default,
    Installation,
    CommandLine,
}

impl Origin {
    const fn name(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Installation => "settings.json",
            Self::CommandLine => "command line",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Resolved<T> {
    pub value: T,
    pub origin: Origin,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fallback: Option<String>,
}

impl<T> Resolved<T> {
    fn default(value: T) -> Self {
        Self {
            value,
            origin: Origin::Default,
            fallback: None,
        }
    }

    fn layer(&mut self, parsed: Result<T, String>, origin: Origin) -> Result<(), Rejection> {
        match parsed {
            Ok(value) if origin > self.origin => {
                self.value = value;
                self.origin = origin;
                Ok(())
            }
            Ok(_) => Ok(()),
            Err(reason) => {
                self.fallback = Some(format!("{} value rejected: {reason}", origin.name()));
                Err(Rejection::InvalidValue(reason))
            }
        }
    }
}

enum Rejection {
    UnknownKey,
    InvalidValue(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EffectiveConfig {
    pub cache_mode: Resolved<CacheMode>,
    #[serde(rename = "sessionTimeoutMs", serialize_with = "serialize_milliseconds")]
    pub session_timeout: Resolved<Option<Duration>>,
    pub ignored: Vec<String>,
}

impl EffectiveConfig {
    pub fn resolve(settings_path: &Path, overrides: Overrides) -> Result<Self, SettingsError> {
        let Overrides(mut config) = overrides;
        let settings = document::load::<Settings>(settings_path).map_err(SettingsError)?;
        for (key, value) in settings.map(|settings| settings.values).unwrap_or_default() {
            if let Err(Rejection::UnknownKey) = config.set(&key, &value, Origin::Installation) {
                config.ignored.push(key);
            }
        }
        Ok(config)
    }

    fn set(&mut self, key: &str, value: &Value, origin: Origin) -> Result<(), Rejection> {
        match key {
            "cacheMode" => self.cache_mode.layer(cache_mode(value), origin),
            "sessionTimeoutMs" => self.session_timeout.layer(timeout(value), origin),
            _ => Err(Rejection::UnknownKey),
        }
    }
}

impl Default for EffectiveConfig {
    fn default() -> Self {
        Self {
            cache_mode: Resolved::default(CacheMode::ReadWrite),
            session_timeout: Resolved::default(Some(Duration::from_millis(8_000))),
            ignored: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Overrides(EffectiveConfig);

impl Overrides {
    pub fn parse<I>(arguments: I) -> Result<Self, String>
    where
        I: IntoIterator,
        I::Item: AsRef<str>,
    {
        let mut config = EffectiveConfig::default();
        let mut assigned = Vec::new();
        for argument in arguments {
            let argument = argument.as_ref();
            let Some((key, text)) = argument.split_once('=') else {
                return Err(format!("expected key=value, found {argument}"));
            };
            if assigned.iter().any(|existing| existing == key) {
                return Err(format!("setting {key} is repeated"));
            }
            config
                .set(key, &argument_value(text), Origin::CommandLine)
                .map_err(|rejection| match rejection {
                    Rejection::UnknownKey => format!("unknown setting {key}"),
                    Rejection::InvalidValue(reason) => format!("setting {key}: {reason}"),
                })?;
            assigned.push(key.to_owned());
        }
        Ok(Self(config))
    }
}

#[derive(Debug)]
pub struct SettingsError(String);

impl fmt::Display for SettingsError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "settings.json: {}", self.0)
    }
}

impl std::error::Error for SettingsError {}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Settings {
    values: Map<String, Value>,
}

fn argument_value(text: &str) -> Value {
    match text.parse::<u64>() {
        Ok(number) if number.to_string() == text => number.into(),
        _ => text.into(),
    }
}

fn cache_mode(value: &Value) -> Result<CacheMode, String> {
    match value.as_str() {
        Some("readWrite") => Ok(CacheMode::ReadWrite),
        Some("readOnly") => Ok(CacheMode::ReadOnly),
        Some("off") => Ok(CacheMode::Off),
        _ => Err("expected readWrite, readOnly or off".to_owned()),
    }
}

fn timeout(value: &Value) -> Result<Option<Duration>, String> {
    match value.as_u64() {
        Some(NO_TIMEOUT_MS) => Ok(None),
        Some(milliseconds) if TIMEOUT_MS.contains(&milliseconds) => {
            Ok(Some(Duration::from_millis(milliseconds)))
        }
        _ => Err(format!(
            "expected {NO_TIMEOUT_MS} or an integer from {} to {}",
            TIMEOUT_MS.start(),
            TIMEOUT_MS.end()
        )),
    }
}

fn serialize_milliseconds<S: Serializer>(
    timeout: &Resolved<Option<Duration>>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    Resolved {
        value: timeout
            .value
            .map_or(NO_TIMEOUT_MS, |limit| limit.as_millis() as u64),
        origin: timeout.origin,
        fallback: timeout.fallback.clone(),
    }
    .serialize(serializer)
}
