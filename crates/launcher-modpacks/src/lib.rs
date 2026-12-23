//! Modpacks: Modrinth `.mrpack` files, CurseForge modpack zips and Prism
//! Launcher (or MultiMC) instance exports.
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
mod prism;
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
    Prism,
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
    /// Checked after the download when there is no SHA-1.
    #[serde(skip)]
    pub sha512: Option<String>,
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
    pub project_id: String,
    pub file_id: String,
}

/// A CurseForge file the instance should have but doesn't yet: it needs an API
/// key, or a download by hand.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MissingFile {
    pub project_id: String,
    pub file_id: String,
    pub title: String,
    /// Where it goes, once known.
    pub path: Option<String>,
    pub page_url: String,
}

impl From<ManualFile> for MissingFile {
    fn from(m: ManualFile) -> Self {
        Self { project_id: m.project_id, file_id: m.file_id, title: m.title, path: Some(m.path), page_url: m.page_url }
    }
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
    /// CurseForge files that can't be looked up without an API key.
    pub unresolved: Vec<MissingFile>,
    /// Files left out, with the reason (server-only, unknown kind, ...).
    pub skipped: Vec<String>,
    /// Download hosts outside the ones the `.mrpack` format allows.
    pub foreign_hosts: Vec<String>,
    /// Number of files the pack copies in from its own archive (configs and such).
    pub override_count: usize,
    /// Archive folders copied over the game folder, in order.
    #[serde(skip)]
    pub override_dirs: Vec<String>,
    /// Maximum memory the pack asks for.
    pub memory_mb: Option<u32>,
    pub min_memory_mb: Option<u32>,
    /// Extra Java arguments the exported instance used.
    pub jvm_args: String,
    pub notes: String,
    /// Archive entry with the instance's icon (PNG).
    #[serde(skip)]
    pub icon: Option<String>,
    /// Where files inside the archive came from.
    #[serde(skip)]
    pub known: Vec<(ContentKind, String, Source)>,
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
    #[serde(default)]
    pub memory_mb: Option<u32>,
    #[serde(default)]
    pub missing: Vec<MissingFile>,
}

impl PackLock {
    /// Files still missing: what was added by hand since then is left out.
    pub fn still_missing(&self, game_dir: &Path) -> Vec<MissingFile> {
        let there = |m: &MissingFile| {
            m.path.as_deref().and_then(safe_rel).is_some_and(|rel| {
                let p = game_dir.join(rel);
                p.is_file() || PathBuf::from(format!("{}{}", p.display(), launcher_mods::DISABLED_SUFFIX)).is_file()
            })
        };
        self.missing.iter().filter(|m| !there(m)).cloned().collect()
    }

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
        RawManifest::CurseForge(bytes, list, overrides) => curseforge::parse(&bytes, &list, overrides, providers).await,
        RawManifest::Prism(raw, overrides) => prism::parse(raw, overrides),
    }
}

pub(crate) enum RawManifest {
    /// Index bytes and number of override files.
    Modrinth(Vec<u8>, ZipOverrides),
    /// Manifest, `modlist.html` (mod names) and entries.
    CurseForge(Vec<u8>, String, ZipOverrides),
    Prism(prism::Raw, ZipOverrides),
}

/// Names of the archive's entries, to count and find overrides.
pub(crate) struct ZipOverrides(pub Vec<String>);

impl ZipOverrides {
    pub(crate) fn count_under(&self, dirs: &[String]) -> usize {
        self.0
            .iter()
            .filter(|n| !n.ends_with('/') && !prism::is_index(n) && dirs.iter().any(|d| n.starts_with(&format!("{d}/"))))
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
        let list = read(&mut zip, "modlist.html").map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
        Ok(RawManifest::CurseForge(read(&mut zip, "manifest.json")?, list, names))
    } else if let Some(prefix) = prism::find(&names.0) {
        let text = |b: Vec<u8>| String::from_utf8_lossy(&b).into_owned();
        let pack = read(&mut zip, &format!("{prefix}mmc-pack.json"))?;
        let cfg = read(&mut zip, &format!("{prefix}instance.cfg")).map(text).unwrap_or_default();
        let mut index = Vec::new();
        for n in names.0.iter().filter(|n| prism::is_index(n)) {
            index.push((n.clone(), text(read(&mut zip, n)?)));
        }
        Ok(RawManifest::Prism(prism::Raw { prefix, pack, cfg, index }, names))
    } else {
        Err(PackError::Format("it isn't a Modrinth, CurseForge or Prism Launcher export".into()))
    }
}

/// Copy the pack's override folders over the game folder. With `only`, just
/// those paths. Returns path -> SHA-1 of what was written.
pub(crate) fn extract_overrides(
    pack: &Path,
    dirs: &[String],
    game_dir: &Path,
    only: Option<&std::collections::HashSet<String>>,
    progress: Option<&Progress>,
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
            if prism::is_index(&name) {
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
            let sha1 = copy_hashed(&mut entry, &mut out).map_err(|e| PackError::io(&dest, e))?;
            written.insert(key, sha1);
            if let Some(p) = progress {
                p.file_downloaded();
            }
        }
    }
    Ok(written)
}

/// Copy and return the SHA-1 of what was copied.
fn copy_hashed(from: &mut impl Read, to: &mut impl std::io::Write) -> std::io::Result<String> {
    use sha1::{Digest, Sha1};
    let mut h = Sha1::new();
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let n = from.read(&mut buf)?;
        if n == 0 {
            return Ok(hex::encode(h.finalize()));
        }
        h.update(&buf[..n]);
        to.write_all(&buf[..n])?;
    }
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
            let Some(rel) = safe_rel(rest).filter(|_| !prism::is_index(&name)) else { continue };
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

/// Check SHA-512 hashes, and return path -> SHA-1 for the lock.
pub(crate) fn check_downloads(files: &[PackFile], dir: &Path) -> Result<BTreeMap<String, String>, PackError> {
    use sha2::{Digest, Sha512};
    let mut out = BTreeMap::new();
    for f in files {
        let path = dir.join(safe_rel(&f.path).expect("checked when read"));
        if let (None, Some(want)) = (&f.sha1, &f.sha512) {
            let mut h = Sha512::new();
            let mut file = std::fs::File::open(&path).map_err(|e| PackError::io(&path, e))?;
            std::io::copy(&mut file, &mut h).map_err(|e| PackError::io(&path, e))?;
            if hex::encode(h.finalize()) != *want {
                let _ = std::fs::remove_file(&path);
                return Err(PackError::Invalid(format!("{} was damaged on the way (wrong checksum). Try again.", f.path)));
            }
        }
        let sha1 = match &f.sha1 {
            Some(h) => h.clone(),
            None => sha1_file(&path)?,
        };
        out.insert(f.path.clone(), sha1);
    }
    Ok(out)
}

/// The instance icon in the pack, if it brings one.
pub fn pack_icon(pack: &Path, info: &PackInfo) -> Option<Vec<u8>> {
    let mut zip = zip::ZipArchive::new(std::fs::File::open(pack).ok()?).ok()?;
    let entry = zip.by_name(info.icon.as_deref()?).ok()?;
    let mut buf = Vec::new();
    entry.take(4 * 1024 * 1024).read_to_end(&mut buf).ok()?;
    buf.starts_with(b"\x89PNG").then_some(buf)
}

pub(crate) fn content_meta(instance_dir: &Path, game_dir: &Path) -> ContentManager {
    ContentManager::new(game_dir, instance_dir.join("content.json"))
}

/// Known origins of the pack's files, for those `wanted` by path.
pub(crate) fn sources_of(info: &PackInfo, wanted: impl Fn(&str) -> bool) -> Vec<(ContentKind, String, Source)> {
    let downloaded = info.files.iter().filter_map(|f| {
        let (kind, src) = f.source.clone()?;
        Some((kind, f.path.rsplit('/').next().unwrap_or(&f.path).to_string(), src))
    });
    downloaded.chain(info.known.iter().cloned()).filter(|(k, name, _)| wanted(&format!("{}/{name}", k.folder()))).collect()
}

pub(crate) fn missing_of(info: &PackInfo) -> Vec<MissingFile> {
    info.unresolved.iter().cloned().chain(info.manual.iter().cloned().map(Into::into)).collect()
}

/// Fetch the CurseForge files an instance still misses (needs a key). Files
/// that can only be downloaded by hand stay on the list. Returns what's left.
pub async fn fetch_missing(instance_dir: &Path, game_dir: &Path, providers: &Providers, engine: &Engine, progress: Arc<Progress>) -> Result<Vec<MissingFile>, PackError> {
    let mut lock = PackLock::load(instance_dir).ok_or_else(|| PackError::Invalid("This instance wasn't installed from a modpack.".into()))?;
    let missing = lock.still_missing(game_dir);
    let ids: Vec<u64> = missing.iter().filter_map(|m| m.file_id.parse().ok()).collect();
    let found = curseforge::resolve(&ids, providers).await?;
    let jobs = found.files.iter().map(|f| job_for(f, game_dir.join(safe_rel(&f.path).expect("checked when read")))).collect();
    let report = engine.download_all(jobs, progress).await;
    if let Some((_, first)) = report.failed.first() {
        return Err(PackError::Download { failed: report.failed.len(), first: first.to_string() });
    }
    lock.files.extend(check_downloads(&found.files, game_dir)?);
    let recorded = found.files.iter().filter_map(|f| f.source.clone().map(|(k, s)| (k, f.path.rsplit('/').next().unwrap_or(&f.path).to_string(), s)));
    content_meta(instance_dir, game_dir).record_all(recorded.collect())?;
    lock.missing = found.manual.into_iter().map(Into::into).collect();
    lock.save(instance_dir)?;
    Ok(lock.still_missing(game_dir))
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
    progress.add_planned(info.override_count as u64, 0);
    let jobs: Vec<Job> = info
        .files
        .iter()
        .map(|f| job_for(f, game_dir.join(safe_rel(&f.path).expect("checked when read"))))
        .collect();
    let report = engine.download_all(jobs, progress.clone()).await;
    if let Some((_, first)) = report.failed.first() {
        return Err(PackError::Download { failed: report.failed.len(), first: first.to_string() });
    }
    let files = check_downloads(&info.files, game_dir)?;

    let (pack, dirs, game) = (pack_path.to_path_buf(), info.override_dirs.clone(), game_dir.to_path_buf());
    let overrides = tokio::task::spawn_blocking(move || extract_overrides(&pack, &dirs, &game, None, Some(&progress)))
        .await
        .map_err(|e| PackError::Invalid(e.to_string()))??;

    let content = content_meta(instance_dir, game_dir);
    content.record_all(sources_of(info, |_| true))?;

    let lock = PackLock {
        format: 1,
        pack_format: info.format,
        source,
        name: info.name.clone(),
        version: info.version.clone(),
        game_version: info.game_version.clone(),
        loader: info.loader.clone(),
        files,
        overrides,
        memory_mb: info.memory_mb,
        missing: missing_of(info),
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
