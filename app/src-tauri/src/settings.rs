//! User settings (`<data>/settings.json`). No secrets in here.

use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Applied at next start (the connection pool is created once).
    pub max_concurrent_downloads: usize,
    pub default_max_memory_mb: u32,
    /// Azure application (client) ID for Microsoft sign-in.
    pub msa_client_id: String,
    /// Name used for offline play (only offered when allowed).
    pub offline_name: String,
    pub show_snapshots: bool,
    pub library_view: String,
    /// File name of the imported background inside `<data>/backgrounds`
    /// (empty = none). Video (mp4/webm), GIF or still image.
    pub background: String,
    /// How visible the background is, 0.0 (hidden) to 1.0 (full).
    pub background_opacity: f32,
    /// Blur radius in CSS pixels (0 = sharp).
    pub background_blur: u32,

    // ---- appearance ----
    /// Accent colour, `#rrggbb`.
    pub accent: String,
    /// Background tone: warm, neutral, cool or black.
    pub tone: String,
    /// comfortable or compact.
    pub density: String,
    /// Corner roundness in pixels for cards (buttons scale with it).
    pub radius: u32,
    /// Interface text size in percent.
    pub font_scale: u32,
    pub reduce_motion: bool,

    // ---- Java ----
    /// Java for every instance that doesn't set its own (empty = the
    /// runtime Mojang recommends for each version, downloaded as needed).
    pub java_path: String,
    /// 0 = let Java decide.
    pub default_min_memory_mb: u32,
    /// Added to every instance's own JVM arguments.
    pub jvm_args: String,

    // ---- launching ----
    pub pre_launch: String,
    pub post_exit: String,
    pub wrapper: String,
    /// `KEY=VALUE` per line.
    pub env: String,
    pub fullscreen: bool,
    /// Default window size (0 = the game's default).
    pub game_width: u32,
    pub game_height: u32,
    /// What the launcher window does while a game runs: keep, minimize or hide.
    pub on_launch: String,
    /// Switch to the Logs tab when a game starts.
    pub open_logs_on_launch: bool,

    // ---- downloads ----
    /// 0 = unlimited.
    pub speed_limit_kbps: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            max_concurrent_downloads: 32,
            default_max_memory_mb: 4096,
            msa_client_id: std::env::var("LAUNCHER_MSA_CLIENT_ID").unwrap_or_default(),
            offline_name: "Player".into(),
            show_snapshots: false,
            library_view: "grid".into(),
            background: String::new(),
            background_opacity: 0.35,
            background_blur: 0,
            accent: "#ff7a33".into(),
            tone: "warm".into(),
            density: "comfortable".into(),
            radius: 14,
            font_scale: 100,
            reduce_motion: false,
            java_path: String::new(),
            default_min_memory_mb: 0,
            jvm_args: String::new(),
            pre_launch: String::new(),
            post_exit: String::new(),
            wrapper: String::new(),
            env: String::new(),
            fullscreen: false,
            game_width: 0,
            game_height: 0,
            on_launch: "keep".into(),
            open_logs_on_launch: false,
            speed_limit_kbps: 0,
        }
    }
}

impl Settings {
    pub fn load(path: &Path) -> Self {
        std::fs::read(path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(p) = path.parent() {
            std::fs::create_dir_all(p)?;
        }
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(self).expect("serializable"))?;
        std::fs::rename(tmp, path)
    }

    pub fn sanitized(mut self) -> Self {
        self.max_concurrent_downloads = self.max_concurrent_downloads.clamp(1, 128);
        self.default_max_memory_mb = self.default_max_memory_mb.clamp(512, 65536);
        self.msa_client_id = self.msa_client_id.trim().to_string();
        self.offline_name = self.offline_name.trim().to_string();
        if self.library_view != "list" {
            self.library_view = "grid".into();
        }
        if !self.background_opacity.is_finite() {
            self.background_opacity = 0.35;
        }
        self.background_opacity = self.background_opacity.clamp(0.0, 1.0);
        self.background_blur = self.background_blur.min(40);
        let hex = self.accent.len() == 7 && self.accent.starts_with('#') && self.accent[1..].chars().all(|c| c.is_ascii_hexdigit());
        if !hex {
            self.accent = "#ff7a33".into();
        }
        self.accent = self.accent.to_ascii_lowercase();
        if !matches!(self.tone.as_str(), "warm" | "neutral" | "cool" | "black") {
            self.tone = "warm".into();
        }
        if self.density != "compact" {
            self.density = "comfortable".into();
        }
        self.radius = self.radius.min(24);
        self.font_scale = self.font_scale.clamp(85, 130);
        self.java_path = self.java_path.trim().to_string();
        if self.default_min_memory_mb != 0 {
            self.default_min_memory_mb = self.default_min_memory_mb.clamp(256, self.default_max_memory_mb);
        }
        if self.game_width == 0 || self.game_height == 0 {
            (self.game_width, self.game_height) = (0, 0);
        } else {
            self.game_width = self.game_width.clamp(320, 15360);
            self.game_height = self.game_height.clamp(240, 8640);
        }
        if !matches!(self.on_launch.as_str(), "keep" | "minimize" | "hide") {
            self.on_launch = "keep".into();
        }
        if self.speed_limit_kbps != 0 {
            self.speed_limit_kbps = self.speed_limit_kbps.max(128);
        }
        // Only a bare file name is accepted: the UI can't point this at an
        // arbitrary path through save_settings.
        if self.background.contains(['/', '\\']) || self.background.starts_with('.') {
            self.background.clear();
        }
        self
    }
}
