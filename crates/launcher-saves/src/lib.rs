//! What's inside an instance: worlds (with zip backups), the multiplayer
//! server list, and screenshots.

pub mod nbt;
mod servers;
mod worlds;

pub use servers::{list_servers, ping, save_servers, Server, ServerStatus};
pub use worlds::{
    backup_world, backup_world_in, delete_backup, list_backups, list_worlds, restore_backup, restore_backup_in, stamp, trash_world, world_at, Backup, World,
};

use serde::Serialize;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

#[derive(Debug, thiserror::Error)]
pub enum SavesError {
    #[error("{path}: {source}")]
    Io { path: PathBuf, source: std::io::Error },
    #[error("{0}")]
    Invalid(String),
    #[error("Couldn't reach the server: {0}")]
    Network(String),
    #[error("Backup file problem: {0}")]
    Zip(String),
}

impl SavesError {
    pub(crate) fn io(path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        Self::Io { path: path.into(), source }
    }
}

impl From<zip::result::ZipError> for SavesError {
    fn from(e: zip::result::ZipError) -> Self {
        Self::Zip(e.to_string())
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Screenshot {
    pub file: String,
    pub path: PathBuf,
    pub size: u64,
    /// Unix seconds.
    pub taken: u64,
}

/// Screenshots, newest first.
pub fn list_screenshots(game_dir: &Path) -> Vec<Screenshot> {
    let mut out: Vec<Screenshot> = std::fs::read_dir(game_dir.join("screenshots"))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().and_then(|x| x.to_str()).is_some_and(|x| matches!(x.to_ascii_lowercase().as_str(), "png" | "jpg" | "jpeg")))
        .filter_map(|e| {
            let meta = e.metadata().ok()?;
            Some(Screenshot {
                file: e.file_name().to_str()?.to_string(),
                path: e.path(),
                size: meta.len(),
                taken: meta.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_secs(),
            })
        })
        .collect();
    out.sort_by(|a, b| b.taken.cmp(&a.taken).then(b.file.cmp(&a.file)));
    out
}

/// Move a screenshot to the trash folder.
pub fn trash_screenshot(game_dir: &Path, file: &str, trash_dir: &Path) -> Result<PathBuf, SavesError> {
    worlds::check_name(file)?;
    let src = game_dir.join("screenshots").join(file);
    let dir = trash_dir.join("screenshots");
    std::fs::create_dir_all(&dir).map_err(|e| SavesError::io(&dir, e))?;
    let dest = dir.join(file);
    std::fs::rename(&src, &dest).map_err(|e| SavesError::io(&src, e))?;
    Ok(dest)
}
