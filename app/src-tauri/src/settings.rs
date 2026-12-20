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
        // Only a bare file name is accepted: the UI can't point this at an
        // arbitrary path through save_settings.
        if self.background.contains(['/', '\\']) || self.background.starts_with('.') {
            self.background.clear();
        }
        self
    }
}
