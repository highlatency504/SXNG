use crate::session::Session;
use crate::storage::{LauncherError, Result, read, write};
use chrono::DateTime;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;
use uuid::Uuid;

const DOCUMENT: &str = "launcher-activity.json";

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Activity {
    pub sessions: u64,
    pub total_seconds: u64,
    pub last_started_at: String,
}

pub type Activities = BTreeMap<Uuid, Activity>;

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Document {
    schema_version: u32,
    installations: Activities,
}

pub(crate) fn load(root: &Path, history: &[Session]) -> Result<Activities> {
    match read::<Document>(&root.join(DOCUMENT))? {
        Some(document) if document.schema_version == 1 => Ok(document.installations),
        Some(_) => Err(LauncherError("Unsupported activity schema.".into())),
        None => {
            let mut activities = Activities::new();
            for session in history.iter().rev() {
                add(&mut activities, session);
            }
            Ok(activities)
        }
    }
}

pub(crate) fn save(root: &Path, activities: &Activities) -> Result<()> {
    write(
        root,
        DOCUMENT,
        &Document {
            schema_version: 1,
            installations: activities.clone(),
        },
    )
}

pub(crate) fn add(activities: &mut Activities, session: &Session) {
    let Some(ended_at) = &session.ended_at else {
        return;
    };
    let (Ok(start), Ok(end)) = (
        DateTime::parse_from_rfc3339(&session.started_at),
        DateTime::parse_from_rfc3339(ended_at),
    ) else {
        return;
    };
    let entry = activities.entry(session.installation_id).or_default();
    entry.sessions += 1;
    entry.total_seconds += u64::try_from((end - start).num_seconds()).unwrap_or(0);
    if DateTime::parse_from_rfc3339(&entry.last_started_at).map_or(true, |last| last < start) {
        entry.last_started_at.clone_from(&session.started_at);
    }
}
