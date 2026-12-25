use crate::storage::{Result, lock, read, write};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;

const DOCUMENT: &str = "launcher-settings.json";
const REJECTED: &str = "launcher-settings.rejected.json";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct Preferences {
    pub language: String,
    pub use_glass: bool,
    pub animations: bool,
    pub startup_page: u32,
    pub start_maximized: bool,
    pub library_view: String,
    pub library_sort: String,
    pub controller_on_connect: bool,
    pub button_prompts: String,
    pub interface_scale: u32,
    pub ambient_artwork: bool,
    pub minimize_on_launch: bool,
    pub accent: String,
    pub ambient_intensity: u32,
    pub cover_size: String,
    pub backup_before_session: bool,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            language: "es".into(),
            use_glass: true,
            animations: true,
            startup_page: 0,
            start_maximized: false,
            library_view: "grid".into(),
            library_sort: "recent".into(),
            controller_on_connect: false,
            button_prompts: "auto".into(),
            interface_scale: 100,
            ambient_artwork: true,
            minimize_on_launch: false,
            accent: "aqua".into(),
            ambient_intensity: 100,
            cover_size: "medium".into(),
            backup_before_session: false,
        }
    }
}

impl Preferences {
    fn normalized(mut self) -> Self {
        if self.language != "en" {
            self.language = "es".into();
        }
        if self.startup_page != 1 {
            self.startup_page = 0;
        }
        if self.library_view != "list" {
            self.library_view = "grid".into();
        }
        if !["title", "added", "playtime"].contains(&self.library_sort.as_str()) {
            self.library_sort = "recent".into();
        }
        if !["xbox", "playstation", "nintendo"].contains(&self.button_prompts.as_str()) {
            self.button_prompts = "auto".into();
        }
        if !["artwork", "blue", "violet", "pink", "orange", "lime"].contains(&self.accent.as_str())
        {
            self.accent = "aqua".into();
        }
        if !["small", "large"].contains(&self.cover_size.as_str()) {
            self.cover_size = "medium".into();
        }
        self.ambient_intensity = self.ambient_intensity.clamp(20, 140);
        self.interface_scale = self.interface_scale.clamp(80, 130);
        self
    }
}

pub fn load_preferences(root: &Path) -> Result<Preferences> {
    Ok(read::<Preferences>(&root.join(DOCUMENT))?
        .unwrap_or_default()
        .normalized())
}

pub fn recover_preferences(root: &Path) -> (Preferences, Option<String>) {
    match load_preferences(root) {
        Ok(preferences) => (preferences, None),
        Err(error) => {
            let reason = match fs::rename(root.join(DOCUMENT), root.join(REJECTED)) {
                Ok(()) => error.to_string(),
                Err(blocked) => format!("{error} {blocked}"),
            };
            (Preferences::default(), Some(reason))
        }
    }
}

pub fn save_preferences(root: &Path, preferences: Preferences) -> Result<Preferences> {
    let _gate = lock(root, "launcher-settings.lock")?;
    load_preferences(root)?;
    let preferences = preferences.normalized();
    write(root, DOCUMENT, &preferences)?;
    Ok(preferences)
}
