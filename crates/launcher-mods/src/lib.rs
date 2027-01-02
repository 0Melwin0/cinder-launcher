//! An instance's content: mods, resource packs and shader packs.
//!
//! The files in the game folder are the truth. `content.json` (next to
//! `instance.json`) only remembers what can't be read back from a file: where
//! it came from (provider, project, version) and a cache of hashes and jar
//! metadata keyed by size and modification time, so listing hundreds of mods
//! doesn't re-hash them every time.
//!
//! Disabled files keep their name with `.disabled` appended, the convention
//! other launchers use too.

pub mod meta;
mod plan;
mod sides;
mod together;

pub use meta::JarMeta;
pub use sides::{sides, ModSide, Side};
pub use together::{PackMods, Suggestion, Suggestions};
pub use plan::{apply, check_updates, identify, plan_install, Conflict, InstallPlan, PlannedFile, Target, Update};

use launcher_providers::{ContentKind, Dependency, Provider};
use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};
use std::collections::{BTreeMap, HashMap};
use std::io::Read;
use std::sync::{Arc, LazyLock, Mutex};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

/// Raised when more is read from jars, so remembered metadata is read again.
const META_FORMAT: u32 = 4;

pub const DISABLED_SUFFIX: &str = ".disabled";
pub const KINDS: [ContentKind; 3] = [ContentKind::Mod, ContentKind::ResourcePack, ContentKind::ShaderPack];

#[derive(Debug, thiserror::Error)]
pub enum ModsError {
    #[error("I/O error at {}: {source}", path.display())]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error(transparent)]
    Provider(#[from] launcher_providers::ProviderError),
    #[error(transparent)]
    Download(#[from] launcher_download::DownloadError),
    #[error("{0}")]
    Invalid(String),
}

impl ModsError {
    pub(crate) fn io(path: impl AsRef<Path>, source: std::io::Error) -> Self {
        Self::Io { path: path.as_ref().to_path_buf(), source }
    }
}

/// Where a file came from.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Source {
    pub provider: Provider,
    pub project_id: String,
    pub version_id: String,
    pub version_number: String,
    pub title: String,
    pub icon_url: Option<String>,
    /// Kept to warn about incompatibilities later.
    #[serde(default)]
    pub dependencies: Vec<Dependency>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Record {
    size: u64,
    mtime: u64,
    sha1: String,
    #[serde(default)]
    meta: Option<JarMeta>,
    /// [`META_FORMAT`] when `meta` was read.
    #[serde(default)]
    meta_format: u32,
    #[serde(default)]
    source: Option<Source>,
}

#[derive(Default, Serialize, Deserialize)]
struct ContentFile {
    format: u32,
    /// Key: `<folder>/<file name without .disabled>`.
    items: BTreeMap<String, Record>,
}

/// One file in the instance, as shown to the user.
#[derive(Clone, Debug, Serialize)]
pub struct InstalledItem {
    pub kind: ContentKind,
    /// File name on disk without `.disabled`.
    pub filename: String,
    pub enabled: bool,
    pub size: u64,
    pub sha1: String,
    /// Best available name: provider title, jar display name, or file name.
    pub title: String,
    pub version: String,
    pub mod_id: Option<String>,
    pub icon_url: Option<String>,
    pub source: Option<Source>,
    /// What the jar says about itself.
    pub description: String,
    pub authors: String,
    pub homepage: Option<String>,
    /// Its file says it only runs on players' computers.
    pub client_only: bool,
    /// Mod ids it already contains or never runs with.
    pub excludes: Vec<String>,
    pub warnings: Vec<String>,
}

pub struct ContentManager {
    game_dir: PathBuf,
    meta_path: PathBuf,
}

impl ContentManager {
    /// `meta_path` is the instance's `content.json`.
    pub fn new(game_dir: impl Into<PathBuf>, meta_path: impl Into<PathBuf>) -> Self {
        Self { game_dir: game_dir.into(), meta_path: meta_path.into() }
    }

    pub fn folder(&self, kind: ContentKind) -> PathBuf {
        self.game_dir.join(kind.folder())
    }

    /// One reader-and-writer of a `content.json` at a time. Listing hashes new
    /// files, which takes a while; without this it would save over what was
    /// recorded meanwhile. Managers are made on the fly, so the locks are
    /// shared by path.
    fn lock(&self) -> Arc<Mutex<()>> {
        static LOCKS: LazyLock<Mutex<HashMap<PathBuf, Arc<Mutex<()>>>>> = LazyLock::new(Default::default);
        LOCKS.lock().unwrap_or_else(|e| e.into_inner()).entry(self.meta_path.clone()).or_default().clone()
    }

    fn load(&self) -> ContentFile {
        std::fs::read(&self.meta_path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or(ContentFile { format: 1, items: BTreeMap::new() })
    }

    fn save(&self, c: &ContentFile) -> Result<(), ModsError> {
        if let Some(dir) = self.meta_path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| ModsError::io(dir, e))?;
        }
        let tmp = self.meta_path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(c).expect("serializable")).map_err(|e| ModsError::io(&tmp, e))?;
        std::fs::rename(&tmp, &self.meta_path).map_err(|e| ModsError::io(&self.meta_path, e))
    }

    /// Everything installed. `loader` (the instance's, if any) is used to warn
    /// about mods made for another loader. Blocking: hashes new files.
    pub fn list(&self, loader: Option<&str>) -> Result<Vec<InstalledItem>, ModsError> {
        let lock = self.lock();
        let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut content = self.load();
        let mut seen = std::collections::HashSet::new();
        let mut items = Vec::new();
        let mut changed = false;
        for kind in KINDS {
            let dir = self.folder(kind);
            let Ok(rd) = std::fs::read_dir(&dir) else { continue };
            for entry in rd.flatten() {
                let path = entry.path();
                let Some(name) = path.file_name().and_then(|n| n.to_str()).map(str::to_string) else { continue };
                let Ok(md) = entry.metadata() else { continue };
                if !md.is_file() || name.ends_with(".part") || name.starts_with('.') {
                    continue;
                }
                let (base, enabled) = match name.strip_suffix(DISABLED_SUFFIX) {
                    Some(b) => (b.to_string(), false),
                    None => (name.clone(), true),
                };
                if !is_content_file(kind, &base) {
                    continue;
                }
                let key = format!("{}/{base}", kind.folder());
                seen.insert(key.clone());
                let mtime = md.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
                let rec = content.items.entry(key).or_default();
                if rec.size != md.len() || rec.mtime != mtime || rec.sha1.is_empty() {
                    let sha1 = sha1_file(&path)?;
                    // Different content under the same name: no longer the version we installed.
                    if !rec.sha1.is_empty() && rec.sha1 != sha1 {
                        rec.source = None;
                    }
                    rec.sha1 = sha1;
                    rec.size = md.len();
                    rec.mtime = mtime;
                    rec.meta_format = 0;
                }
                if rec.meta_format != META_FORMAT {
                    rec.meta = if kind == ContentKind::Mod { meta::read_jar_meta(&path) } else { None };
                    rec.meta_format = META_FORMAT;
                    changed = true;
                }
                let title = rec
                    .source
                    .as_ref()
                    .map(|s| s.title.clone())
                    .or_else(|| rec.meta.as_ref().map(|m| m.name.clone()).filter(|n| !n.is_empty()))
                    .unwrap_or_else(|| base.trim_end_matches(".jar").trim_end_matches(".zip").to_string());
                let version = rec
                    .source
                    .as_ref()
                    .map(|s| s.version_number.clone())
                    .or_else(|| rec.meta.as_ref().map(|m| m.version.clone()))
                    .unwrap_or_default();
                let mut warnings = Vec::new();
                if let (Some(l), Some(m)) = (loader, rec.meta.as_ref()) {
                    if !m.loaders.is_empty() && !loader_runs(l, &m.loaders) {
                        warnings.push(format!("Made for {}, this instance uses {}", m.loaders.join("/"), l));
                    }
                }
                items.push(InstalledItem {
                    kind,
                    filename: base,
                    enabled,
                    size: rec.size,
                    sha1: rec.sha1.clone(),
                    title,
                    version,
                    mod_id: rec.meta.as_ref().map(|m| m.mod_id.clone()).filter(|s| !s.is_empty()),
                    icon_url: rec.source.as_ref().and_then(|s| s.icon_url.clone()),
                    source: rec.source.clone(),
                    description: rec.meta.as_ref().map(|m| m.description.clone()).unwrap_or_default(),
                    authors: rec.meta.as_ref().map(|m| m.authors.clone()).unwrap_or_default(),
                    excludes: rec.meta.as_ref().map(|m| m.excludes.clone()).unwrap_or_default(),
                    client_only: rec.meta.as_ref().is_some_and(|m| m.client_only || sides::for_players_only(&m.mod_id)),
                    homepage: rec.meta.as_ref().and_then(|m| m.homepage.clone()),
                    warnings,
                });
            }
        }
        let before = content.items.len();
        content.items.retain(|k, _| seen.contains(k));
        changed |= before != content.items.len();
        if changed {
            self.save(&content)?;
        }
        add_conflict_warnings(&mut items);
        items.sort_by_key(|a| (a.kind as u8, a.title.to_lowercase()));
        Ok(items)
    }

    fn path_of(&self, kind: ContentKind, filename: &str) -> Result<(PathBuf, PathBuf), ModsError> {
        check_filename(filename)?;
        let dir = self.folder(kind);
        Ok((dir.join(filename), dir.join(format!("{filename}{DISABLED_SUFFIX}"))))
    }

    pub fn set_enabled(&self, kind: ContentKind, filename: &str, enabled: bool) -> Result<(), ModsError> {
        let (on, off) = self.path_of(kind, filename)?;
        let (from, to) = if enabled { (off, on) } else { (on, off) };
        if from.exists() {
            std::fs::rename(&from, &to).map_err(|e| ModsError::io(&from, e))?;
        }
        Ok(())
    }

    pub fn remove(&self, kind: ContentKind, filename: &str) -> Result<(), ModsError> {
        let (on, off) = self.path_of(kind, filename)?;
        for p in [on, off] {
            if p.exists() {
                std::fs::remove_file(&p).map_err(|e| ModsError::io(&p, e))?;
            }
        }
        let lock = self.lock();
        let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut c = self.load();
        if c.items.remove(&format!("{}/{filename}", kind.folder())).is_some() {
            self.save(&c)?;
        }
        Ok(())
    }

    /// Remember where a file came from (after downloading it).
    pub fn record(&self, kind: ContentKind, filename: &str, source: Source) -> Result<(), ModsError> {
        self.record_all(vec![(kind, filename.to_string(), source)])
    }

    /// The same for many files at once. Works for disabled files too.
    pub fn record_all(&self, files: Vec<(ContentKind, String, Source)>) -> Result<(), ModsError> {
        if files.is_empty() {
            return Ok(());
        }
        let lock = self.lock();
        let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut c = self.load();
        for (kind, filename, source) in files {
            let (on, off) = self.path_of(kind, &filename)?;
            let path = if off.is_file() && !on.is_file() { off } else { on };
            let md = std::fs::metadata(&path).map_err(|e| ModsError::io(&path, e))?;
            c.items.insert(
                format!("{}/{filename}", kind.folder()),
                Record {
                    size: md.len(),
                    mtime: md.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs()),
                    sha1: sha1_file(&path)?,
                    meta: if kind == ContentKind::Mod { meta::read_jar_meta(&path) } else { None },
                    meta_format: META_FORMAT,
                    source: Some(source),
                },
            );
        }
        self.save(&c)
    }

    /// The picture inside a mod or pack file, for files no site has an icon for.
    pub fn icon(&self, kind: ContentKind, filename: &str) -> Result<Option<Vec<u8>>, ModsError> {
        let (on, off) = self.path_of(kind, filename)?;
        let path = if on.is_file() { on } else { off };
        let named = self.load().items.get(&format!("{}/{filename}", kind.folder())).and_then(|r| r.meta.as_ref()?.icon.clone());
        Ok(meta::read_icon(&path, named.as_deref()))
    }

    /// Attach provider info to files that were added by hand (identified by hash).
    pub fn adopt(&self, found: &HashMap<(ContentKind, String), Source>) -> Result<(), ModsError> {
        if found.is_empty() {
            return Ok(());
        }
        let lock = self.lock();
        let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut c = self.load();
        for ((kind, filename), source) in found {
            if let Some(r) = c.items.get_mut(&format!("{}/{filename}", kind.folder())) {
                r.source = Some(source.clone());
            }
        }
        self.save(&c)
    }
}

/// Mods only run on the loader they were made for, except that Quilt loads
/// Fabric mods.
pub fn loader_runs(instance_loader: &str, mod_loaders: &[String]) -> bool {
    mod_loaders.iter().any(|l| l == instance_loader || (instance_loader == "quilt" && l == "fabric"))
}

fn add_conflict_warnings(items: &mut [InstalledItem]) {
    // Two enabled jars declaring the same mod id: the game refuses to start.
    let mut by_id: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, it) in items.iter().enumerate() {
        if let (true, Some(id)) = (it.enabled && it.kind == ContentKind::Mod, &it.mod_id) {
            by_id.entry(id.clone()).or_default().push(i);
        }
    }
    for idx in by_id.values().filter(|v| v.len() > 1) {
        let names: Vec<String> = idx.iter().map(|&i| items[i].filename.clone()).collect();
        for &i in idx {
            let others: Vec<&str> = names.iter().filter(|n| **n != items[i].filename).map(String::as_str).collect();
            items[i].warnings.push(format!("Same mod as {}", others.join(", ")));
        }
    }
    // Declared incompatibilities between installed projects.
    let projects: HashMap<String, String> = items
        .iter()
        .filter(|i| i.enabled)
        .filter_map(|i| i.source.as_ref().map(|s| (s.project_id.clone(), i.title.clone())))
        .collect();
    for it in items.iter_mut().filter(|i| i.enabled) {
        let Some(src) = &it.source else { continue };
        for d in &src.dependencies {
            if d.kind == launcher_providers::DependencyKind::Incompatible {
                if let Some(t) = d.project_id.as_ref().and_then(|p| projects.get(p)) {
                    it.warnings.push(format!("Incompatible with {t}"));
                }
            }
        }
    }
}

fn is_content_file(kind: ContentKind, name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    match kind {
        ContentKind::Mod => lower.ends_with(".jar") || lower.ends_with(".litemod"),
        _ => lower.ends_with(".zip"),
    }
}

/// File names come from providers: one plain path component only.
pub fn check_filename(name: &str) -> Result<(), ModsError> {
    let ok = !name.is_empty()
        && name != "."
        && name != ".."
        && !name.contains(['/', '\\', ':', '\0'])
        && !name.starts_with('.')
        && name.len() <= 255;
    if ok {
        Ok(())
    } else {
        Err(ModsError::Invalid(format!("unusable file name {name:?}")))
    }
}

pub fn sha1_file(path: &Path) -> Result<String, ModsError> {
    let mut f = std::fs::File::open(path).map_err(|e| ModsError::io(path, e))?;
    let mut h = Sha1::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf).map_err(|e| ModsError::io(path, e))?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(hex::encode(h.finalize()))
}
