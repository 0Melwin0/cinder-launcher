//! Modpacks: Modrinth `.mrpack` files and CurseForge modpack zips.
//!
//! A pack is read into a [`PackInfo`] (what it needs and which files it
//! brings), installed into an empty game folder, and remembered in a
//! [`PackLock`] (`pack.json` next to `instance.json`). The lock records the
//! hash of every file the pack put there, so an update can tell the pack's
//! files from the player's own changes: edited configs, disabled mods and added
//! files are left alone (see [`update`]).

mod curseforge;
mod export;
mod mrpack;
mod update;

pub use export::{export, ExportOptions, ExportReport};
pub use update::{apply_update, plan_update, UpdatePlan};

use launcher_download::{Engine, Job, Progress};
use launcher_mods::{sha1_file, ContentManager, ModsError, Source};
use launcher_providers::{ContentKind, Provider, ProviderError, Providers};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

/// File next to `instance.json` that remembers the installed pack.
pub const LOCK_FILE: &str = "pack.json";

#[derive(Debug, thiserror::Error)]
pub enum PackError {
    #[error("{path}: {source}")]
    Io { path: PathBuf, source: std::io::Error },
    #[error("This file isn't a modpack the launcher can read: {0}")]
    Format(String),
    #[error("{0}")]
    Invalid(String),
    #[error(transparent)]
    Provider(#[from] ProviderError),
    #[error(transparent)]
    Mods(#[from] ModsError),
    #[error("{failed} download(s) failed; first: {first}")]
    Download { failed: usize, first: String },
}

impl PackError {
    pub(crate) fn io(path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        Self::Io { path: path.into(), source }
    }
}

impl From<zip::result::ZipError> for PackError {
    fn from(e: zip::result::ZipError) -> Self {
        Self::Format(e.to_string())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PackFormat {
    Modrinth,
    #[serde(rename = "curseforge")]
    CurseForge,
}

/// The mod loader a pack asks for.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackLoader {
    /// fabric, quilt, forge or neoforge.
    pub kind: String,
    pub version: String,
}

/// One file the pack downloads.
#[derive(Clone, Debug, Serialize)]
pub struct PackFile {
    /// Relative to the game folder, `/`-separated, already checked to stay inside it.
    pub path: String,
    #[serde(skip)]
    pub urls: Vec<String>,
    pub sha1: Option<String>,
    pub size: u64,
    /// Known for CurseForge packs (they list project and file ids).
    #[serde(skip)]
    pub source: Option<(ContentKind, Source)>,
}

/// A file the author only allows to be downloaded from the CurseForge website.
#[derive(Clone, Debug, Serialize)]
pub struct ManualFile {
    pub title: String,
    pub filename: String,
    pub path: String,
    pub page_url: String,
}

/// What a pack contains, ready to show before installing.
#[derive(Clone, Debug, Serialize)]
pub struct PackInfo {
    pub format: PackFormat,
    pub name: String,
    pub version: String,
    pub summary: String,
    pub author: String,
    pub game_version: String,
    pub loader: Option<PackLoader>,
    pub files: Vec<PackFile>,
    pub manual: Vec<ManualFile>,
    /// Files left out, with the reason (server-only, unknown kind, ...).
    pub skipped: Vec<String>,
    /// Download hosts outside the ones the `.mrpack` format allows.
    pub foreign_hosts: Vec<String>,
    /// Number of files the pack copies in from its own archive (configs and such).
    pub override_count: usize,
    /// Archive folders copied over the game folder, in order.
    #[serde(skip)]
    pub override_dirs: Vec<String>,
}

/// Where an installed pack came from, so it can be updated.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackSource {
    pub provider: Provider,
    pub project_id: String,
    pub version_id: String,
    pub title: String,
    #[serde(default)]
    pub icon_url: Option<String>,
}

/// `pack.json`: what the pack put in the game folder.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PackLock {
    pub format: u32,
    pub pack_format: PackFormat,
    pub source: Option<PackSource>,
    pub name: String,
    pub version: String,
    pub game_version: String,
    pub loader: Option<PackLoader>,
    /// Downloaded files: game-folder path -> SHA-1.
    pub files: BTreeMap<String, String>,
    /// Files copied from the pack archive: path -> SHA-1 as written.
    pub overrides: BTreeMap<String, String>,
}

impl PackLock {
    pub fn load(instance_dir: &Path) -> Option<Self> {
        std::fs::read(instance_dir.join(LOCK_FILE)).ok().and_then(|b| serde_json::from_slice(&b).ok())
    }

    pub fn save(&self, instance_dir: &Path) -> Result<(), PackError> {
        let path = instance_dir.join(LOCK_FILE);
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(self).expect("serializable")).map_err(|e| PackError::io(&tmp, e))?;
        std::fs::rename(&tmp, &path).map_err(|e| PackError::io(&path, e))
    }
}

/// A pack path as a safe relative path inside the game folder, or `None` if it
/// is absolute, climbs out with `..`, names a drive, or is empty.
pub fn safe_rel(path: &str) -> Option<PathBuf> {
    let path = path.replace('\\', "/");
    if path.is_empty() || path.starts_with('/') || path.contains(':') {
        return None;
    }
    let p = PathBuf::from(&path);
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::Normal(part) => out.push(part),
            Component::CurDir => {}
            _ => return None,
        }
    }
    (!out.as_os_str().is_empty()).then_some(out)
}

/// Read a pack's description. CurseForge packs list only file ids, so they are
/// looked up (that needs a CurseForge API key).
pub async fn read_pack(path: &Path, providers: &Providers) -> Result<PackInfo, PackError> {
    let p = path.to_path_buf();
    let raw = tokio::task::spawn_blocking(move || read_manifest(&p)).await.map_err(|e| PackError::Invalid(e.to_string()))??;
    match raw {
        RawManifest::Modrinth(bytes, overrides) => mrpack::parse(&bytes, overrides),
        RawManifest::CurseForge(bytes, overrides) => curseforge::parse(&bytes, overrides, providers).await,
    }
}

pub(crate) enum RawManifest {
    /// Index bytes and number of override files.
    Modrinth(Vec<u8>, ZipOverrides),
    CurseForge(Vec<u8>, ZipOverrides),
}

/// Names of the archive's entries, to count and find overrides.
pub(crate) struct ZipOverrides(pub Vec<String>);

impl ZipOverrides {
    pub(crate) fn count_under(&self, dirs: &[String]) -> usize {
        self.0
            .iter()
            .filter(|n| !n.ends_with('/') && dirs.iter().any(|d| n.starts_with(&format!("{d}/"))))
            .count()
    }
}

fn read_manifest(path: &Path) -> Result<RawManifest, PackError> {
    let file = std::fs::File::open(path).map_err(|e| PackError::io(path, e))?;
    let mut zip = zip::ZipArchive::new(file)?;
    let names = ZipOverrides(zip.file_names().map(str::to_string).collect());
    let read = |zip: &mut zip::ZipArchive<std::fs::File>, name: &str| -> Result<Vec<u8>, PackError> {
        let mut f = zip.by_name(name)?;
        if f.size() > 64 * 1024 * 1024 {
            return Err(PackError::Format(format!("{name} is too large")));
        }
        let mut buf = Vec::with_capacity(f.size() as usize);
        f.read_to_end(&mut buf).map_err(|e| PackError::io(path, e))?;
        Ok(buf)
    };
    if names.0.iter().any(|n| n == "modrinth.index.json") {
        Ok(RawManifest::Modrinth(read(&mut zip, "modrinth.index.json")?, names))
    } else if names.0.iter().any(|n| n == "manifest.json") {
        Ok(RawManifest::CurseForge(read(&mut zip, "manifest.json")?, names))
    } else {
        Err(PackError::Format("it has neither modrinth.index.json nor manifest.json".into()))
    }
}

/// Copy the pack's override folders over the game folder. With `only`, just
/// those paths. Returns path -> SHA-1 of what was written.
pub(crate) fn extract_overrides(
    pack: &Path,
    dirs: &[String],
    game_dir: &Path,
    only: Option<&std::collections::HashSet<String>>,
) -> Result<BTreeMap<String, String>, PackError> {
    let file = std::fs::File::open(pack).map_err(|e| PackError::io(pack, e))?;
    let mut zip = zip::ZipArchive::new(file)?;
    let mut written = BTreeMap::new();
    // Later folders (client-overrides) win over earlier ones (overrides).
    for dir in dirs {
        let prefix = format!("{dir}/");
        for i in 0..zip.len() {
            let mut entry = zip.by_index(i)?;
            let name = entry.name().replace('\\', "/");
            let Some(rest) = name.strip_prefix(&prefix) else { continue };
            if entry.is_dir() || rest.is_empty() {
                continue;
            }
            let Some(rel) = safe_rel(rest) else {
                tracing::warn!(entry = %name, "skipping unsafe path in modpack");
                continue;
            };
            let key = rel_key(&rel);
            if only.is_some_and(|o| !o.contains(&key)) {
                continue;
            }
            let dest = game_dir.join(&rel);
            if let Some(parent) = dest.parent() {
                std::fs::create_dir_all(parent).map_err(|e| PackError::io(parent, e))?;
            }
            let mut out = std::fs::File::create(&dest).map_err(|e| PackError::io(&dest, e))?;
            std::io::copy(&mut entry, &mut out).map_err(|e| PackError::io(&dest, e))?;
            drop(out);
            written.insert(key, sha1_file(&dest)?);
        }
    }
    Ok(written)
}

/// The SHA-1 of each override file in the archive (to compare before writing).
pub(crate) fn override_hashes(pack: &Path, dirs: &[String]) -> Result<BTreeMap<String, String>, PackError> {
    use sha1::{Digest, Sha1};
    let file = std::fs::File::open(pack).map_err(|e| PackError::io(pack, e))?;
    let mut zip = zip::ZipArchive::new(file)?;
    let mut out = BTreeMap::new();
    for dir in dirs {
        let prefix = format!("{dir}/");
        for i in 0..zip.len() {
            let mut entry = zip.by_index(i)?;
            let name = entry.name().replace('\\', "/");
            let Some(rest) = name.strip_prefix(&prefix) else { continue };
            if entry.is_dir() || rest.is_empty() {
                continue;
            }
            let Some(rel) = safe_rel(rest) else { continue };
            let mut h = Sha1::new();
            std::io::copy(&mut entry, &mut h).map_err(|e| PackError::io(pack, e))?;
            out.insert(rel_key(&rel), hex::encode(h.finalize()));
        }
    }
    Ok(out)
}

/// `/`-separated key for a relative path.
pub(crate) fn rel_key(rel: &Path) -> String {
    rel.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/")
}

pub(crate) fn job_for(f: &PackFile, dest: PathBuf) -> Job {
    let mut job = Job::new(&f.urls[0], dest);
    for m in &f.urls[1..] {
        job = job.mirror(m);
    }
    if let Some(h) = &f.sha1 {
        job = job.sha1(h);
    }
    if f.size > 0 {
        job = job.size(f.size);
    }
    job
}

pub(crate) fn content_meta(instance_dir: &Path, game_dir: &Path) -> ContentManager {
    ContentManager::new(game_dir, instance_dir.join("content.json"))
}

/// Install a pack into an empty game folder. Files are downloaded first; the
/// pack's own files are copied in only after every download succeeded.
pub async fn install(
    pack_path: &Path,
    info: &PackInfo,
    instance_dir: &Path,
    game_dir: &Path,
    source: Option<PackSource>,
    engine: &Engine,
    progress: Arc<Progress>,
) -> Result<PackLock, PackError> {
    let jobs: Vec<Job> = info
        .files
        .iter()
        .map(|f| job_for(f, game_dir.join(safe_rel(&f.path).expect("checked when read"))))
        .collect();
    let report = engine.download_all(jobs, progress).await;
    if let Some((_, first)) = report.failed.first() {
        return Err(PackError::Download { failed: report.failed.len(), first: first.to_string() });
    }

    let (pack, dirs, game) = (pack_path.to_path_buf(), info.override_dirs.clone(), game_dir.to_path_buf());
    let overrides = tokio::task::spawn_blocking(move || extract_overrides(&pack, &dirs, &game, None))
        .await
        .map_err(|e| PackError::Invalid(e.to_string()))??;

    let content = content_meta(instance_dir, game_dir);
    for f in &info.files {
        if let Some((kind, src)) = &f.source {
            let name = f.path.rsplit('/').next().unwrap_or(&f.path);
            content.record(*kind, name, src.clone())?;
        }
    }

    let lock = PackLock {
        format: 1,
        pack_format: info.format,
        source,
        name: info.name.clone(),
        version: info.version.clone(),
        game_version: info.game_version.clone(),
        loader: info.loader.clone(),
        files: info.files.iter().filter_map(|f| f.sha1.clone().map(|h| (f.path.clone(), h))).collect(),
        overrides,
    };
    lock.save(instance_dir)?;
    Ok(lock)
}

/// Download a pack version's file (from Modrinth or CurseForge) into `dir`.
/// Returns the file's path. Packs whose author turned off downloads outside
/// the website can't be fetched; the error says where to get it by hand.
pub async fn download_pack(version: &launcher_providers::ProjectVersion, dir: &Path, engine: &Engine, progress: Arc<Progress>) -> Result<PathBuf, PackError> {
    let file = version.primary_file().ok_or_else(|| PackError::Invalid("this version has no file".into()))?;
    let Some(url) = &file.url else {
        return Err(PackError::Invalid(format!(
            "The author only allows this pack to be downloaded from the website. Download it from {} and import the file.",
            version.page_url
        )));
    };
    let name = file.filename.replace(['/', '\\', ':'], "_");
    let dest = dir.join(&name);
    let mut job = Job::new(url, dest.clone());
    if let Some(h) = &file.sha1 {
        job = job.sha1(h);
    }
    if file.size > 0 {
        job = job.size(file.size);
    }
    let report = engine.download_all(vec![job], progress).await;
    if let Some((_, first)) = report.failed.first() {
        return Err(PackError::Download { failed: 1, first: first.to_string() });
    }
    Ok(dest)
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unsafe_paths_are_refused() {
        assert_eq!(safe_rel("mods/a.jar"), Some(PathBuf::from("mods").join("a.jar")));
        assert_eq!(safe_rel("./config\\x.toml"), Some(PathBuf::from("config").join("x.toml")));
        for bad in ["../evil.jar", "mods/../../x", "/etc/passwd", "C:/Windows/x.dll", "C:x", "", "."] {
            assert_eq!(safe_rel(bad), None, "{bad}");
        }
    }
}
