//! Instances: one folder each (`instance.json` + `minecraft/` game dir),
//! indexed in SQLite for instant listing, search and sorting.
//!
//! All methods do blocking file and database I/O; async callers should use
//! `spawn_blocking`.

mod index;
mod model;

pub use index::{compare_versions, ListQuery, SortBy, SyncStats};
pub use model::{InstanceConfig, InstanceSummary, JavaSettings, LaunchOverrides, Loader, CONFIG_FILE, FORMAT_VERSION, GAME_DIR};

use index::Index;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, thiserror::Error)]
pub enum InstanceError {
    #[error("I/O error at {}: {source}", path.display())]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("invalid {} in {}: {source}", CONFIG_FILE, path.display())]
    Json {
        path: PathBuf,
        #[source]
        source: serde_json::Error,
    },
    #[error("index database error: {0}")]
    Db(#[from] rusqlite::Error),
    #[error("instance '{0}' not found")]
    NotFound(String),
    #[error("instance name cannot be empty")]
    EmptyName,
}

impl InstanceError {
    pub(crate) fn io(path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        Self::Io { path: path.into(), source }
    }
}

/// A loaded instance.
#[derive(Clone, Debug)]
pub struct Instance {
    pub dir: PathBuf,
    pub config: InstanceConfig,
}

impl Instance {
    pub fn game_dir(&self) -> PathBuf {
        self.dir.join(GAME_DIR)
    }
    pub fn mod_count(&self) -> u32 {
        index::count_mods(&self.game_dir())
    }
}

pub struct InstanceManager {
    root: PathBuf,
    trash: PathBuf,
    index: Mutex<Index>,
}

pub(crate) fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

pub(crate) fn read_config(dir: &Path) -> Result<InstanceConfig, InstanceError> {
    let path = dir.join(CONFIG_FILE);
    let bytes = std::fs::read(&path).map_err(|e| InstanceError::io(&path, e))?;
    serde_json::from_slice(&bytes).map_err(|e| InstanceError::Json { path, source: e })
}

fn write_config(dir: &Path, cfg: &InstanceConfig) -> Result<(), InstanceError> {
    let path = dir.join(CONFIG_FILE);
    let tmp = dir.join(format!("{CONFIG_FILE}.tmp"));
    let data = serde_json::to_vec_pretty(cfg).expect("serializable");
    std::fs::write(&tmp, data).map_err(|e| InstanceError::io(&tmp, e))?;
    std::fs::rename(&tmp, &path).map_err(|e| InstanceError::io(&path, e))
}

/// Folder name from a display name: keeps it readable, strips characters that
/// are invalid on any OS, avoids reserved Windows names.
fn folder_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| if c.is_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.' | '(' | ')') { c } else { '_' })
        .collect();
    let cleaned = cleaned.trim().trim_end_matches('.').trim().to_string();
    let reserved = ["con", "prn", "aux", "nul", "com1", "com2", "com3", "lpt1", "lpt2", "lpt3"];
    if cleaned.is_empty() || reserved.contains(&cleaned.to_lowercase().as_str()) {
        "instance".into()
    } else {
        cleaned.chars().take(64).collect()
    }
}

impl InstanceManager {
    /// `root` = instances folder, `db` = index database, `trash` = where deleted instances go.
    pub fn open(root: impl Into<PathBuf>, db: &Path, trash: impl Into<PathBuf>) -> Result<Self, InstanceError> {
        let root = root.into();
        std::fs::create_dir_all(&root).map_err(|e| InstanceError::io(&root, e))?;
        let mut index = Index::open(db)?;
        index.sync(&root)?;
        Ok(Self { root, trash: trash.into(), index: Mutex::new(index) })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Re-scan folders (picks up instances added or edited outside the launcher).
    pub fn sync(&self) -> Result<SyncStats, InstanceError> {
        self.index.lock().unwrap().sync(&self.root)
    }

    pub fn list(&self, q: &ListQuery) -> Result<Vec<InstanceSummary>, InstanceError> {
        self.index.lock().unwrap().list(q)
    }

    pub fn categories(&self) -> Result<Vec<String>, InstanceError> {
        self.index.lock().unwrap().categories()
    }

    pub fn get(&self, id: &str) -> Result<Instance, InstanceError> {
        let dir = self
            .index
            .lock()
            .unwrap()
            .dir_of(id)?
            .ok_or_else(|| InstanceError::NotFound(id.into()))?;
        let config = read_config(&dir)?;
        Ok(Instance { dir, config })
    }

    fn unique_dir(&self, name: &str) -> PathBuf {
        let base = folder_name(name);
        let mut dir = self.root.join(&base);
        let mut n = 2;
        while dir.exists() {
            dir = self.root.join(format!("{base} ({n})"));
            n += 1;
        }
        dir
    }

    pub fn create(&self, name: &str, game_version: &str, loader: Loader) -> Result<Instance, InstanceError> {
        let name = name.trim();
        if name.is_empty() {
            return Err(InstanceError::EmptyName);
        }
        let dir = self.unique_dir(name);
        std::fs::create_dir_all(dir.join(GAME_DIR)).map_err(|e| InstanceError::io(&dir, e))?;
        let config = InstanceConfig {
            format: FORMAT_VERSION,
            id: uuid::Uuid::new_v4().simple().to_string(),
            name: name.into(),
            game_version: game_version.into(),
            loader,
            icon: None,
            category: None,
            favorite: false,
            java: JavaSettings::default(),
            resolution: None,
            launch: Default::default(),
            created_at: now(),
            last_played: None,
            play_time_secs: 0,
            notes: String::new(),
        };
        write_config(&dir, &config)?;
        self.index.lock().unwrap().upsert(&dir, &config)?;
        Ok(Instance { dir, config })
    }

    /// Change settings. The folder keeps its name, so renaming never moves files
    /// (safe while the game is running).
    pub fn update(&self, id: &str, change: impl FnOnce(&mut InstanceConfig)) -> Result<Instance, InstanceError> {
        let mut inst = self.get(id)?;
        let original_id = inst.config.id.clone();
        change(&mut inst.config);
        inst.config.id = original_id;
        inst.config.name = inst.config.name.trim().to_string();
        if inst.config.name.is_empty() {
            return Err(InstanceError::EmptyName);
        }
        write_config(&inst.dir, &inst.config)?;
        self.index.lock().unwrap().upsert(&inst.dir, &inst.config)?;
        Ok(inst)
    }

    /// Record a finished play session.
    pub fn record_play(&self, id: &str, started_at: u64, seconds: u64) -> Result<Instance, InstanceError> {
        self.update(id, |c| {
            c.last_played = Some(started_at);
            c.play_time_secs += seconds;
        })
    }

    /// Copy an instance (worlds, configs, mods; not logs or crash reports).
    pub fn clone_instance(&self, id: &str, new_name: &str) -> Result<Instance, InstanceError> {
        let src = self.get(id)?;
        let new_name = new_name.trim();
        if new_name.is_empty() {
            return Err(InstanceError::EmptyName);
        }
        let dir = self.unique_dir(new_name);
        copy_dir(&src.dir, &dir, &src.dir)?;
        let mut config = src.config.clone();
        config.id = uuid::Uuid::new_v4().simple().to_string();
        config.name = new_name.into();
        config.created_at = now();
        config.last_played = None;
        config.play_time_secs = 0;
        write_config(&dir, &config)?;
        self.index.lock().unwrap().upsert(&dir, &config)?;
        Ok(Instance { dir, config })
    }

    /// Move an instance to the trash folder (recoverable until the trash is emptied).
    pub fn delete(&self, id: &str) -> Result<PathBuf, InstanceError> {
        let inst = self.get(id)?;
        std::fs::create_dir_all(&self.trash).map_err(|e| InstanceError::io(&self.trash, e))?;
        let name = inst.dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let dest = self.trash.join(format!("{name}-{}", now()));
        if std::fs::rename(&inst.dir, &dest).is_err() {
            // Different volume: copy, then remove.
            copy_dir(&inst.dir, &dest, &inst.dir)?;
            std::fs::remove_dir_all(&inst.dir).map_err(|e| InstanceError::io(&inst.dir, e))?;
        }
        self.index.lock().unwrap().remove(id)?;
        Ok(dest)
    }
}

fn copy_dir(src: &Path, dst: &Path, root: &Path) -> Result<(), InstanceError> {
    std::fs::create_dir_all(dst).map_err(|e| InstanceError::io(dst, e))?;
    for entry in std::fs::read_dir(src).map_err(|e| InstanceError::io(src, e))? {
        let entry = entry.map_err(|e| InstanceError::io(src, e))?;
        let path = entry.path();
        let rel = path.strip_prefix(root).unwrap_or(&path);
        let skip = [Path::new(GAME_DIR).join("logs"), Path::new(GAME_DIR).join("crash-reports")];
        if skip.iter().any(|s| rel == s) || rel == Path::new(&format!("{CONFIG_FILE}.tmp")) {
            continue;
        }
        let target = dst.join(entry.file_name());
        let ft = entry.file_type().map_err(|e| InstanceError::io(&path, e))?;
        if ft.is_dir() {
            copy_dir(&path, &target, root)?;
        } else if ft.is_file() {
            std::fs::copy(&path, &target).map_err(|e| InstanceError::io(&path, e))?;
        }
    }
    Ok(())
}
