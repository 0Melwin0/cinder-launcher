//! Mod loaders: list the versions available for a Minecraft release and
//! install a loader profile on top of an installed vanilla version.
//!
//! - Fabric and Quilt publish ready-made launcher profiles on their meta
//!   servers ([`fabric`]).
//! - Forge and NeoForge ship an installer jar: its profile is extracted and
//!   its client-side processors are run (patching the game jar), the same
//!   steps the official installer performs ([`forge`], [`processors`]).
//!
//! In both cases the result is a `versions/<id>/<id>.json` that inherits from
//! the vanilla version; `launcher_mc::Installer::install(id)` then downloads
//! its libraries and merges the two profiles.

mod error;
pub mod fabric;
pub mod forge;
pub mod processors;
mod server;

pub use error::LoaderError;

use launcher_download::{Engine, Job, Progress};
use launcher_mc::{Installed, Installer, Layout};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LoaderKind {
    Fabric,
    Quilt,
    Forge,
    NeoForge,
}

impl LoaderKind {
    pub fn name(self) -> &'static str {
        match self {
            LoaderKind::Fabric => "Fabric",
            LoaderKind::Quilt => "Quilt",
            LoaderKind::Forge => "Forge",
            LoaderKind::NeoForge => "NeoForge",
        }
    }
    pub fn slug(self) -> &'static str {
        match self {
            LoaderKind::Fabric => "fabric",
            LoaderKind::Quilt => "quilt",
            LoaderKind::Forge => "forge",
            LoaderKind::NeoForge => "neoforge",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "fabric" => Some(Self::Fabric),
            "quilt" => Some(Self::Quilt),
            "forge" => Some(Self::Forge),
            "neoforge" => Some(Self::NeoForge),
            _ => None,
        }
    }
}

/// One loader release usable with a given Minecraft version.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct LoaderVersion {
    pub version: String,
    /// Not marked beta/alpha by its publisher.
    pub stable: bool,
    /// The publisher's pick for this Minecraft version (Forge "recommended",
    /// otherwise the newest stable build).
    pub recommended: bool,
}

/// Which loader build to install, for which Minecraft version.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoaderRequest {
    pub kind: LoaderKind,
    pub game: String,
    pub version: String,
}

/// Base URLs, overridable for tests.
#[derive(Clone, Debug)]
pub struct Endpoints {
    pub fabric_meta: String,
    pub quilt_meta: String,
    pub forge_maven: String,
    pub forge_files: String,
    pub neoforge_maven: String,
}

impl Default for Endpoints {
    fn default() -> Self {
        Self {
            fabric_meta: "https://meta.fabricmc.net".into(),
            quilt_meta: "https://meta.quiltmc.org".into(),
            forge_maven: "https://maven.minecraftforge.net".into(),
            forge_files: "https://files.minecraftforge.net".into(),
            neoforge_maven: "https://maven.neoforged.net".into(),
        }
    }
}

impl Endpoints {
    /// Every service at one base URL (a mock server), under its own prefix.
    pub fn with_base(base: &str) -> Self {
        let b = base.trim_end_matches('/');
        Self {
            fabric_meta: format!("{b}/fabric"),
            quilt_meta: format!("{b}/quilt"),
            forge_maven: format!("{b}/forge-maven"),
            forge_files: format!("{b}/forge-files"),
            neoforge_maven: format!("{b}/neoforge"),
        }
    }
}

/// What was installed, as recorded in `meta/loaders/` so later launches don't
/// need the network.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Marker {
    /// The profile id under `versions/`.
    id: String,
}

#[derive(Clone)]
pub struct Loaders {
    engine: Engine,
    installer: Installer,
    endpoints: Endpoints,
    installing: Arc<tokio::sync::Mutex<()>>,
}

impl Loaders {
    pub fn new(engine: Engine, installer: Installer) -> Self {
        Self::with_endpoints(engine, installer, Endpoints::default())
    }

    pub fn with_endpoints(engine: Engine, installer: Installer, endpoints: Endpoints) -> Self {
        Self { engine, installer, endpoints, installing: Default::default() }
    }

    fn layout(&self) -> &Layout {
        self.installer.layout()
    }

    /// Loader releases for `game`, newest first. Empty when the loader has
    /// none for that Minecraft version.
    pub async fn versions(&self, kind: LoaderKind, game: &str) -> Result<Vec<LoaderVersion>, LoaderError> {
        match kind {
            LoaderKind::Fabric | LoaderKind::Quilt => fabric::versions(self, kind, game).await,
            LoaderKind::Forge => forge::forge_versions(self, game).await,
            LoaderKind::NeoForge => forge::neoforge_versions(self, game).await,
        }
    }

    /// Install `req.kind` `req.version` for `req.game` and return the merged profile,
    /// ready to launch. `vanilla` must be the installed `game` version, and
    /// `java` a Java able to run it (Forge/NeoForge run their installer
    /// tools with it).
    ///
    /// A loader installed before is reused without network access unless
    /// `force` is set (repair), which fetches and re-runs everything.
    pub async fn install(
        &self,
        req: &LoaderRequest,
        vanilla: &Installed,
        java: &Path,
        force: bool,
        progress: Arc<Progress>,
    ) -> Result<Installed, LoaderError> {
        let (kind, game, version) = (req.kind, req.game.as_str(), req.version.as_str());
        if vanilla.version.id != game {
            return Err(LoaderError::Invalid(format!(
                "vanilla install is {} but the loader is for {game}",
                vanilla.version.id
            )));
        }
        let marker_path = self.marker_path(kind, game, version);
        // One at a time: installer tools write shared files. Whoever waited
        // finds the finished install below.
        let installing = self.installing.lock().await;
        let known = if force { None } else { read_marker(&marker_path) };
        let id = match known.filter(|id| self.layout().version_json(id).is_file()) {
            Some(id) => id,
            None => {
                let id = match kind {
                    LoaderKind::Fabric | LoaderKind::Quilt => fabric::install_profile(self, kind, game, version).await?,
                    LoaderKind::Forge | LoaderKind::NeoForge => {
                        forge::install(self, kind, game, version, vanilla, java, progress.clone()).await?
                    }
                };
                write_marker(&marker_path, &Marker { id: id.clone() })?;
                id
            }
        };
        drop(installing);
        tracing::info!(loader = kind.slug(), %game, %version, %id, "installing loader profile");
        Ok(self.installer.install(&id, progress).await?)
    }

    fn marker_path(&self, kind: LoaderKind, game: &str, version: &str) -> PathBuf {
        let safe = |s: &str| s.replace(|c: char| !(c.is_ascii_alphanumeric() || "._-+".contains(c)), "_");
        self.layout()
            .meta()
            .join("loaders")
            .join(format!("{}-{}-{}.json", kind.slug(), safe(game), safe(version)))
    }

    /// Download `url` to `cache` (always refreshed), falling back to the
    /// cached copy when offline, and parse it.
    async fn fetch_json<T: serde::de::DeserializeOwned>(&self, url: &str, cache: &Path) -> Result<T, LoaderError> {
        if let Err(e) = self.engine.download(Job::new(url, cache).always_fetch()).await {
            if !cache.is_file() {
                return Err(e.into());
            }
            tracing::warn!(error = %e, %url, "refresh failed, using cached copy");
        }
        let bytes = std::fs::read(cache).map_err(|e| LoaderError::io(cache, e))?;
        serde_json::from_slice(&bytes).map_err(|e| LoaderError::Json { what: url.to_string(), source: e })
    }
}

/// Numeric-aware version order: `14.23.5.2860` > `14.23.5.859`,
/// `1.0-beta.10` > `1.0-beta.9`, and a release beats its pre-releases.
pub fn compare_versions(a: &str, b: &str) -> std::cmp::Ordering {
    fn tokens(s: &str) -> Vec<Result<u64, String>> {
        let mut out = Vec::new();
        let mut cur = String::new();
        let mut digits = false;
        for c in s.chars() {
            if c.is_ascii_alphanumeric() {
                if !cur.is_empty() && c.is_ascii_digit() != digits {
                    out.push(if digits { Ok(cur.parse().unwrap_or(u64::MAX)) } else { Err(cur.clone()) });
                    cur.clear();
                }
                digits = c.is_ascii_digit();
                cur.push(c);
            } else if !cur.is_empty() {
                out.push(if digits { Ok(cur.parse().unwrap_or(u64::MAX)) } else { Err(cur.clone()) });
                cur.clear();
            }
        }
        if !cur.is_empty() {
            out.push(if digits { Ok(cur.parse().unwrap_or(u64::MAX)) } else { Err(cur) });
        }
        out
    }
    let split = |s: &str| match s.split_once('-') {
        Some((core, pre)) => (tokens(core), Some(tokens(pre))),
        None => (tokens(s), None),
    };
    let ((ca, pa), (cb, pb)) = (split(a), split(b));
    // Numbers sort before words at the same position (Ok < Err).
    ca.cmp(&cb).then_with(|| match (pa, pb) {
        (None, None) => std::cmp::Ordering::Equal,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (Some(_), None) => std::cmp::Ordering::Less,
        (Some(x), Some(y)) => x.cmp(&y),
    })
}

/// Recommend the newest stable build, or the newest of all when every build
/// is a beta. `list` is newest first; keeps an existing recommendation.
pub(crate) fn mark_recommended(list: &mut [LoaderVersion]) {
    if list.iter().any(|v| v.recommended) {
        return;
    }
    if let Some(i) = list.iter().position(|v| v.stable).or((!list.is_empty()).then_some(0)) {
        list[i].recommended = true;
    }
}

fn read_marker(path: &Path) -> Option<String> {
    let m: Marker = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    Some(m.id)
}

fn write_marker(path: &Path, marker: &Marker) -> Result<(), LoaderError> {
    write_atomic(path, &serde_json::to_vec_pretty(marker).expect("serializable"))
}

/// Write via a temporary file and rename, creating parent folders.
pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), LoaderError> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| LoaderError::io(dir, e))?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, bytes).map_err(|e| LoaderError::io(&tmp, e))?;
    std::fs::rename(&tmp, path).map_err(|e| LoaderError::io(path, e))
}

/// Profile ids end up as folder names; refuse anything that isn't one plain
/// path component.
pub(crate) fn check_profile_id(id: &str) -> Result<(), LoaderError> {
    let ok = !id.is_empty()
        && id != "."
        && id != ".."
        && !id.contains(['/', '\\', ':', '\0'])
        && id.len() <= 200;
    if ok {
        Ok(())
    } else {
        Err(LoaderError::Invalid(format!("unusable profile id {id:?}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cmp::Ordering::*;

    #[test]
    fn version_order() {
        assert_eq!(compare_versions("0.20.0-beta.9", "0.20.0-beta.10"), Less);
        assert_eq!(compare_versions("0.20.0-beta.9", "0.20.0"), Less);
        assert_eq!(compare_versions("14.23.5.2860", "14.23.5.859"), Greater);
        assert_eq!(compare_versions("26.4.1.3-beta", "26.4.1.2-beta"), Greater);
        assert_eq!(compare_versions("1.0", "1.0"), Equal);
    }

    #[test]
    fn recommends_newest_when_all_beta() {
        let v = |s: &str, stable| LoaderVersion { version: s.into(), stable, recommended: false };
        let mut list = vec![v("2-beta", false), v("1-beta", false)];
        mark_recommended(&mut list);
        assert!(list[0].recommended);
        let mut list = vec![v("2-beta", false), v("1", true)];
        mark_recommended(&mut list);
        assert!(list[1].recommended && !list[0].recommended);
    }
}
