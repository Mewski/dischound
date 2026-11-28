//! What Dischound remembers between launches: the last collected snapshot
//! and the view preferences.

use std::{fs, path::PathBuf};

use serde::{Deserialize, Serialize};

use crate::graph::{Grouping, Snapshot};

const VERSION: u32 = 1;

#[derive(Default, Deserialize)]
pub struct Saved {
    version: u32,
    pub snapshot: Option<Snapshot>,
    /// Seconds since the Unix epoch when the snapshot arrived.
    pub collected_at: Option<u64>,
    #[serde(default)]
    pub grouping: Grouping,
    /// `None` follows the system appearance.
    #[serde(default)]
    pub dark: Option<bool>,
}

/// The same shape as [`Saved`], borrowing the snapshot so saving never
/// copies it.
#[derive(Serialize)]
pub struct SavedRef<'a> {
    version: u32,
    pub snapshot: Option<&'a Snapshot>,
    pub collected_at: Option<u64>,
    pub grouping: Grouping,
    pub dark: Option<bool>,
}

fn path() -> Option<PathBuf> {
    Some(dirs::data_dir()?.join("Dischound").join("state.json"))
}

/// Loads saved state; anything missing, unreadable, or from another version
/// gives the defaults.
pub fn load() -> Saved {
    path()
        .and_then(|path| fs::read(path).ok())
        .and_then(|bytes| serde_json::from_slice::<Saved>(&bytes).ok())
        .filter(|saved| saved.version == VERSION)
        .unwrap_or_default()
}

impl<'a> SavedRef<'a> {
    pub fn new(
        snapshot: Option<&'a Snapshot>,
        collected_at: Option<u64>,
        grouping: Grouping,
        dark: Option<bool>,
    ) -> Self {
        Self {
            version: VERSION,
            snapshot,
            collected_at,
            grouping,
            dark,
        }
    }

    /// Writes atomically: to a temporary file, then renamed over the old one.
    pub fn store(&self) -> anyhow::Result<()> {
        let path = path().ok_or_else(|| anyhow::anyhow!("no data directory"))?;
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, serde_json::to_vec(self)?)?;
        fs::rename(tmp, path)?;
        Ok(())
    }
}
