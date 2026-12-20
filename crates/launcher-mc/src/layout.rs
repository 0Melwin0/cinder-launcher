//! On-disk layout of shared launcher data (see docs/ARCHITECTURE.md §4).

use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct Layout {
    root: PathBuf,
}

impl Layout {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// Platform default: `%APPDATA%\launcher`, `~/Library/Application Support/launcher`,
    /// or `$XDG_DATA_HOME/launcher` (`~/.local/share/launcher`).
    pub fn platform_default() -> Option<Self> {
        let base = if cfg!(windows) {
            std::env::var_os("APPDATA").map(PathBuf::from)
        } else if cfg!(target_os = "macos") {
            std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/Application Support"))
        } else {
            std::env::var_os("XDG_DATA_HOME")
                .map(PathBuf::from)
                .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
        }?;
        Some(Self::new(base.join("launcher")))
    }

    pub fn root(&self) -> &Path {
        &self.root
    }
    pub fn meta(&self) -> PathBuf {
        self.root.join("meta")
    }
    pub fn manifest_file(&self) -> PathBuf {
        self.meta().join("version_manifest_v2.json")
    }
    pub fn libraries(&self) -> PathBuf {
        self.root.join("libraries")
    }
    pub fn library(&self, rel: &str) -> PathBuf {
        join_rel(&self.libraries(), rel)
    }
    pub fn assets(&self) -> PathBuf {
        self.root.join("assets")
    }
    pub fn asset_index(&self, id: &str) -> PathBuf {
        self.assets().join("indexes").join(format!("{id}.json"))
    }
    pub fn asset_object(&self, rel: &str) -> PathBuf {
        join_rel(&self.assets().join("objects"), rel)
    }
    pub fn log_config(&self, id: &str) -> PathBuf {
        self.assets().join("log_configs").join(id)
    }
    pub fn version_dir(&self, id: &str) -> PathBuf {
        self.root.join("versions").join(id)
    }
    pub fn version_json(&self, id: &str) -> PathBuf {
        self.version_dir(id).join(format!("{id}.json"))
    }
    pub fn client_jar(&self, id: &str) -> PathBuf {
        self.version_dir(id).join(format!("{id}.jar"))
    }
    pub fn runtimes(&self) -> PathBuf {
        self.root.join("runtimes")
    }
    pub fn store(&self) -> PathBuf {
        self.root.join("store")
    }
    pub fn instances(&self) -> PathBuf {
        self.root.join("instances")
    }
}

/// Join a `/`-separated relative path, rejecting anything that could escape `base`.
fn join_rel(base: &Path, rel: &str) -> PathBuf {
    let mut p = base.to_path_buf();
    for part in rel.split('/') {
        if part.is_empty() || part == "." || part == ".." || part.contains(['\\', ':']) {
            continue;
        }
        p.push(part);
    }
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rel_paths_cannot_escape() {
        let l = Layout::new("/data");
        assert_eq!(l.library("../../etc/passwd"), Path::new("/data/libraries/etc/passwd"));
        assert_eq!(l.library("a/b.jar"), Path::new("/data/libraries/a/b.jar"));
    }
}
