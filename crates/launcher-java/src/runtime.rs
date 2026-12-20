//! Mojang-managed Java runtimes (the same builds the official launcher uses).

use crate::discover::JAVA_EXE;
use crate::JavaError;
use launcher_download::{Engine, Job, Progress};
use serde::Deserialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub const RUNTIMES_URL: &str = "https://launchermeta.mojang.com/v1/products/java-runtime/2ec0cc96c44e5a76b9c8b7c39df7210883d12871/all.json";

/// Mojang's platform key for this machine.
pub fn platform_key() -> Option<&'static str> {
    use std::env::consts::{ARCH, OS};
    Some(match (OS, ARCH) {
        ("windows", "x86_64") => "windows-x64",
        ("windows", "x86") => "windows-x86",
        ("windows", "aarch64") => "windows-arm64",
        ("macos", "aarch64") => "mac-os-arm64",
        ("macos", _) => "mac-os",
        ("linux", "x86_64") => "linux",
        ("linux", "x86") => "linux-i386",
        _ => return None,
    })
}

#[derive(Debug, Deserialize)]
struct RuntimeEntry {
    manifest: ManifestRef,
    version: RuntimeVersion,
}

#[derive(Debug, Deserialize)]
struct ManifestRef {
    sha1: String,
    size: u64,
    url: String,
}

#[derive(Debug, Deserialize)]
struct RuntimeVersion {
    name: String,
}

#[derive(Debug, Deserialize)]
struct RuntimeManifest {
    files: HashMap<String, RuntimeFile>,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum RuntimeFile {
    File {
        #[serde(default)]
        executable: bool,
        downloads: FileDownloads,
    },
    Directory,
    Link {
        target: String,
    },
}

#[derive(Debug, Deserialize)]
struct FileDownloads {
    raw: Raw,
}

#[derive(Debug, Deserialize)]
struct Raw {
    sha1: String,
    size: u64,
    url: String,
}

#[derive(Clone, Debug)]
pub struct InstalledRuntime {
    pub component: String,
    pub version: String,
    pub java: PathBuf,
}

pub struct RuntimeManager {
    engine: Engine,
    /// `<data>/runtimes`
    root: PathBuf,
    /// `<data>/meta`
    meta: PathBuf,
}

impl RuntimeManager {
    pub fn new(engine: Engine, root: impl Into<PathBuf>, meta: impl Into<PathBuf>) -> Self {
        Self { engine, root: root.into(), meta: meta.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn runtime_dir(&self, component: &str) -> PathBuf {
        self.root.join(sanitize(component))
    }

    /// Java executable inside an installed runtime directory.
    pub fn java_in(dir: &Path) -> PathBuf {
        let mac = dir.join("jre.bundle/Contents/Home/bin").join(JAVA_EXE);
        if mac.is_file() {
            mac
        } else {
            dir.join("bin").join(JAVA_EXE)
        }
    }

    /// Download (or verify/repair) the runtime `component`, e.g. `java-runtime-delta`.
    pub async fn ensure(&self, component: &str, progress: Arc<Progress>) -> Result<InstalledRuntime, JavaError> {
        let platform = platform_key().ok_or(JavaError::UnsupportedPlatform)?;

        let index_path = self.meta.join("java-runtimes.json");
        if let Err(e) = self
            .engine
            .download(Job::new(RUNTIMES_URL, &index_path).always_fetch())
            .await
        {
            if !index_path.exists() {
                return Err(e.into());
            }
            tracing::warn!(error = %e, "java runtime index refresh failed, using cached copy");
        }
        let index: HashMap<String, HashMap<String, Vec<RuntimeEntry>>> = read_json(&index_path).await?;
        let entry = index
            .get(platform)
            .and_then(|p| p.get(component))
            .and_then(|v| v.first())
            .ok_or_else(|| JavaError::UnknownRuntime {
                component: component.into(),
                platform: platform.into(),
            })?;

        let manifest_path = self.meta.join("java-runtimes").join(format!("{}.json", entry.manifest.sha1));
        self.engine
            .download(
                Job::new(&entry.manifest.url, &manifest_path)
                    .sha1(&entry.manifest.sha1)
                    .size(entry.manifest.size),
            )
            .await?;
        let manifest: RuntimeManifest = read_json(&manifest_path).await?;

        let dir = self.runtime_dir(component);
        let mut jobs = Vec::new();
        let mut executables = Vec::new();
        let mut links = Vec::new();
        for (rel, file) in &manifest.files {
            let Some(dest) = safe_join(&dir, rel) else {
                tracing::warn!(%rel, "skipping runtime entry with unsafe path");
                continue;
            };
            match file {
                RuntimeFile::File { executable, downloads } => {
                    if *executable {
                        executables.push(dest.clone());
                    }
                    jobs.push(
                        Job::new(&downloads.raw.url, dest)
                            .sha1(&downloads.raw.sha1)
                            .size(downloads.raw.size),
                    );
                }
                RuntimeFile::Directory => {
                    tokio::fs::create_dir_all(&dest)
                        .await
                        .map_err(|e| JavaError::Io { path: dest.clone(), source: e })?;
                }
                RuntimeFile::Link { target } => links.push((dest, target.clone())),
            }
        }
        let report = self.engine.download_all(jobs, progress).await;
        if let Some((path, err)) = report.failed.into_iter().next() {
            return Err(JavaError::RuntimeDownload { path, reason: err.to_string() });
        }
        finish_unix(&executables, &links).await?;

        let java = Self::java_in(&dir);
        if !java.is_file() {
            return Err(JavaError::Io {
                path: java,
                source: std::io::Error::new(std::io::ErrorKind::NotFound, "runtime has no java executable"),
            });
        }
        Ok(InstalledRuntime {
            component: component.into(),
            version: entry.version.name.clone(),
            java,
        })
    }
}

#[cfg(unix)]
async fn finish_unix(executables: &[PathBuf], links: &[(PathBuf, String)]) -> Result<(), JavaError> {
    use std::os::unix::fs::PermissionsExt;
    for exe in executables {
        tokio::fs::set_permissions(exe, std::fs::Permissions::from_mode(0o755))
            .await
            .map_err(|e| JavaError::Io { path: exe.clone(), source: e })?;
    }
    for (link, target) in links {
        let _ = tokio::fs::remove_file(link).await;
        if let Some(parent) = link.parent() {
            let _ = tokio::fs::create_dir_all(parent).await;
        }
        tokio::fs::symlink(target, link)
            .await
            .map_err(|e| JavaError::Io { path: link.clone(), source: e })?;
    }
    Ok(())
}

#[cfg(not(unix))]
async fn finish_unix(_: &[PathBuf], links: &[(PathBuf, String)]) -> Result<(), JavaError> {
    if !links.is_empty() {
        tracing::debug!(count = links.len(), "ignoring symlinks in runtime manifest on this platform");
    }
    Ok(())
}

fn sanitize(component: &str) -> String {
    component
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
        .collect()
}

/// Join a `/`-separated relative path; `None` if it would leave `base`.
pub(crate) fn safe_join(base: &Path, rel: &str) -> Option<PathBuf> {
    let mut p = base.to_path_buf();
    for part in rel.split('/') {
        match part {
            "" | "." => continue,
            ".." => return None,
            _ if part.contains(['\\', ':']) => return None,
            _ => p.push(part),
        }
    }
    Some(p)
}

async fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T, JavaError> {
    let bytes = tokio::fs::read(path)
        .await
        .map_err(|e| JavaError::Io { path: path.into(), source: e })?;
    serde_json::from_slice(&bytes).map_err(|e| JavaError::Json { path: path.into(), source: e })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_join_rejects_escape() {
        assert!(safe_join(Path::new("/r"), "../x").is_none());
        assert!(safe_join(Path::new("/r"), "a/../../x").is_none());
        assert_eq!(safe_join(Path::new("/r"), "bin/java").unwrap(), Path::new("/r/bin/java"));
    }

    #[test]
    fn parses_manifest_entries() {
        let json = r#"{"files":{
            "bin":{"type":"directory"},
            "bin/java":{"type":"file","executable":true,"downloads":{"raw":{"sha1":"aa","size":1,"url":"u"}}},
            "legal/x":{"type":"link","target":"../y"}}}"#;
        let m: RuntimeManifest = serde_json::from_str(json).unwrap();
        assert_eq!(m.files.len(), 3);
        assert!(matches!(m.files["bin/java"], RuntimeFile::File { executable: true, .. }));
    }
}
