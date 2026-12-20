//! `instance.json`: the source of truth for one instance (ADR-2).

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub const FORMAT_VERSION: u32 = 1;
pub const CONFIG_FILE: &str = "instance.json";
pub const GAME_DIR: &str = "minecraft";

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Loader {
    #[default]
    Vanilla,
    Fabric { version: String },
    Quilt { version: String },
    Forge { version: String },
    NeoForge { version: String },
}

impl Loader {
    pub fn kind(&self) -> &'static str {
        match self {
            Loader::Vanilla => "vanilla",
            Loader::Fabric { .. } => "fabric",
            Loader::Quilt { .. } => "quilt",
            Loader::Forge { .. } => "forge",
            Loader::NeoForge { .. } => "neoforge",
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct JavaSettings {
    /// Explicit Java executable; `None` = the Mojang runtime the version asks for.
    #[serde(default)]
    pub path: Option<PathBuf>,
    #[serde(default)]
    pub min_memory_mb: Option<u32>,
    /// `None` = launcher default.
    #[serde(default)]
    pub max_memory_mb: Option<u32>,
    #[serde(default)]
    pub jvm_args: Vec<String>,
}

/// Per-instance launch settings. `None` means "use the global setting"; an
/// empty string turns a global command off for this instance.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct LaunchOverrides {
    /// Shell command run before the game starts; a non-zero exit cancels the launch.
    pub pre_launch: Option<String>,
    /// Shell command run after the game exits.
    pub post_exit: Option<String>,
    /// Program to run Java through, e.g. `prime-run` or `gamemoderun`.
    pub wrapper: Option<String>,
    /// Extra environment variables, `KEY=VALUE` per line.
    pub env: Option<String>,
    pub fullscreen: Option<bool>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct InstanceConfig {
    #[serde(default = "format_version")]
    pub format: u32,
    pub id: String,
    pub name: String,
    pub game_version: String,
    #[serde(default)]
    pub loader: Loader,
    /// Built-in icon key, or `custom` for `icon.png` in the instance folder.
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub category: Option<String>,
    #[serde(default)]
    pub favorite: bool,
    #[serde(default)]
    pub java: JavaSettings,
    #[serde(default)]
    pub resolution: Option<(u32, u32)>,
    /// Launch hooks and options; `None` fields use the launcher's defaults.
    #[serde(default)]
    pub launch: LaunchOverrides,
    /// Unix seconds.
    pub created_at: u64,
    #[serde(default)]
    pub last_played: Option<u64>,
    #[serde(default)]
    pub play_time_secs: u64,
    #[serde(default)]
    pub notes: String,
}

fn format_version() -> u32 {
    FORMAT_VERSION
}

/// Row shown in lists (from the index, no JSON parsing).
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct InstanceSummary {
    pub id: String,
    pub name: String,
    pub game_version: String,
    pub loader: String,
    pub category: Option<String>,
    pub favorite: bool,
    pub icon: Option<String>,
    pub created_at: u64,
    pub last_played: Option<u64>,
    pub play_time_secs: u64,
    pub mod_count: u32,
}
