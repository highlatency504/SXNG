use std::{
    io,
    path::{Path, PathBuf},
    time::Duration,
};

use serde::Serialize;
use sxng_engine::{
    cache::{self, Cache},
    hle,
    session::{
        Build, BuildChange, CacheMode, EffectiveConfig, InstallationId, InstallationSpace,
        Overrides, SettingsError, SpaceError,
    },
};

use super::GuestImage;
use crate::arguments::Installation;

pub(crate) enum PrepareError {
    Image(io::Error),
    Space(SpaceError),
    Settings(SettingsError),
}

pub(crate) struct Request {
    data_dir: PathBuf,
    id: InstallationId,
    overrides: Overrides,
}

impl Request {
    pub(crate) fn parse(installation: Installation) -> Result<Self, String> {
        let id = InstallationId::parse(&installation.id)
            .ok_or_else(|| "invalid installation identifier".to_owned())?;
        let overrides = Overrides::parse(&installation.settings)?;
        Ok(Self {
            data_dir: installation.data_dir,
            id,
            overrides,
        })
    }

    pub(crate) fn prepare(self, image: &mut GuestImage) -> Result<Prepared, PrepareError> {
        let build = Build::of(&mut image.file).map_err(PrepareError::Image)?;
        let pending = InstallationSpace::prepare(&self.data_dir, self.id, build)
            .map_err(PrepareError::Space)?;
        let config = EffectiveConfig::resolve(pending.settings(), self.overrides)
            .map_err(PrepareError::Settings)?;
        let space = pending.commit().map_err(PrepareError::Space)?;
        let mode = match config.cache_mode.value {
            CacheMode::ReadWrite => cache::Mode::ReadWrite,
            CacheMode::ReadOnly => cache::Mode::ReadOnly,
            CacheMode::Off => cache::Mode::Off,
        };
        let cache = Cache::open(space.cache(), mode);
        Ok(Prepared {
            space,
            config,
            cache,
        })
    }
}

pub(crate) struct Prepared {
    space: InstallationSpace,
    config: EffectiveConfig,
    cache: io::Result<Cache>,
}

impl Prepared {
    pub(crate) fn saves(&self) -> &Path {
        self.space.saves()
    }

    pub(crate) fn time_limit(&self) -> Duration {
        self.config.session_timeout.value
    }

    pub(crate) fn report(&self) -> SessionReport<'_> {
        SessionReport {
            installation_id: self.space.id(),
            build: self.space.build(),
            build_change: self.space.change(),
            paths: Paths {
                root: self.space.root(),
                saves: self.space.saves(),
                cache: self.space.cache(),
                logs: self.space.logs(),
            },
            config: &self.config,
            cache_error: match &self.cache {
                Ok(cache) => cache.staging_failure().map(ToString::to_string),
                Err(error) => Some(error.to_string()),
            },
            services: &hle::CATALOG,
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SessionReport<'a> {
    installation_id: InstallationId,
    build: Build,
    build_change: BuildChange,
    paths: Paths<'a>,
    config: &'a EffectiveConfig,
    #[serde(skip_serializing_if = "Option::is_none")]
    cache_error: Option<String>,
    services: &'static [hle::Service],
}

#[derive(Serialize)]
struct Paths<'a> {
    root: &'a Path,
    saves: &'a Path,
    cache: &'a Path,
    logs: &'a Path,
}
