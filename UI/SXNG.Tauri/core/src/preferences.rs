use crate::storage::{Result, lock, read, write};
use serde::{Deserialize, Serialize};
use std::path::Path;

const DOCUMENT: &str = "launcher-settings.json";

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
        self
    }
}

pub fn load_preferences(root: &Path) -> Result<Preferences> {
    Ok(read::<Preferences>(&root.join(DOCUMENT))?
        .unwrap_or_default()
        .normalized())
}

pub fn save_preferences(root: &Path, preferences: Preferences) -> Result<Preferences> {
    let _gate = lock(root, "launcher-settings.lock")?;
    load_preferences(root)?;
    let preferences = preferences.normalized();
    write(root, DOCUMENT, &preferences)?;
    Ok(preferences)
}
