//! Install (or verify/repair) a vanilla version: metadata, client jar,
//! libraries, logging config, asset index and assets.

use crate::assets::AssetIndex;
use crate::layout::Layout;
use crate::manifest::{ManifestEntry, VersionManifest, MANIFEST_URL};
use crate::rules::Environment;
use crate::version::VersionJson;
use launcher_download::{BatchReport, DownloadError, Engine, Job, Progress};
use serde::de::DeserializeOwned;
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Debug, thiserror::Error)]
pub enum InstallError {
    #[error(transparent)]
    Download(#[from] DownloadError),
    #[error("invalid JSON in {}: {source}", path.display())]
    Json {
        path: PathBuf,
        #[source]
        source: serde_json::Error,
    },
    #[error("cannot read {}: {source}", path.display())]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("unknown Minecraft version '{0}'")]
    UnknownVersion(String),
    #[error("version '{0}' inherits from too many levels of profiles")]
    InheritanceTooDeep(String),
    #[error("version '{0}' has no {1}")]
    Missing(String, &'static str),
    #[error("{count} file(s) failed to download; first: {first}")]
    Failed { count: usize, first: String },
}

#[derive(Clone, Debug, Default)]
pub struct InstallSummary {
    pub version: String,
    pub downloaded: usize,
    pub skipped: usize,
    pub libraries: usize,
    pub assets: usize,
}

/// Everything the launch step needs after a successful install.
#[derive(Clone, Debug)]
pub struct Installed {
    pub summary: InstallSummary,
    pub version: VersionJson,
    pub asset_index_id: String,
    pub asset_index: AssetIndex,
}

#[derive(Clone)]
pub struct Installer {
    engine: Engine,
    layout: Layout,
    env: Environment,
}

impl Installer {
    pub fn new(engine: Engine, layout: Layout, env: Environment) -> Self {
        Self { engine, layout, env }
    }

    pub fn layout(&self) -> &Layout {
        &self.layout
    }

    /// Fetch the version manifest; fall back to the cached copy when offline.
    pub async fn manifest(&self) -> Result<VersionManifest, InstallError> {
        let path = self.layout.manifest_file();
        if let Err(e) = self.engine.download(Job::new(MANIFEST_URL, &path).always_fetch()).await {
            if !path.exists() {
                return Err(e.into());
            }
            tracing::warn!(error = %e, "manifest refresh failed, using cached copy");
        }
        read_json(&path).await
    }

    /// Fetch (or reuse, if its SHA-1 matches) a version JSON.
    pub async fn version_json(&self, entry: &ManifestEntry) -> Result<VersionJson, InstallError> {
        let path = self.layout.version_json(&entry.id);
        self.engine
            .download(Job::new(&entry.url, &path).sha1(&entry.sha1))
            .await?;
        read_json(&path).await
    }

    /// Download and verify everything needed to launch `id` (`latest-release` works).
    /// Re-running repairs missing or corrupted files and skips valid ones.
    ///
    /// `id` may also name a loader profile already written to
    /// `versions/<id>/<id>.json` (by `launcher-loaders`): its parent is
    /// installed first and the two are merged.
    pub async fn install(&self, id: &str, progress: Arc<Progress>) -> Result<Installed, InstallError> {
        self.install_depth(id, progress, 0).await
    }

    fn install_depth<'a>(
        &'a self,
        id: &'a str,
        progress: Arc<Progress>,
        depth: u8,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Installed, InstallError>> + Send + 'a>> {
        Box::pin(async move {
            if let Some(child) = self.local_profile(id).await? {
                if depth >= 3 {
                    return Err(InstallError::InheritanceTooDeep(id.to_string()));
                }
                return self.install_inherited(child, progress, depth).await;
            }
            self.install_vanilla(id, progress).await
        })
    }

    /// A locally written profile that inherits from another version.
    async fn local_profile(&self, id: &str) -> Result<Option<VersionJson>, InstallError> {
        let path = self.layout.version_json(id);
        if !tokio::fs::try_exists(&path).await.unwrap_or(false) {
            return Ok(None);
        }
        let v: VersionJson = read_json(&path).await?;
        Ok(v.inherits_from.is_some().then_some(v))
    }

    async fn install_inherited(&self, child: VersionJson, progress: Arc<Progress>, depth: u8) -> Result<Installed, InstallError> {
        let parent_id = child.inherits_from.clone().expect("checked by local_profile");
        let base = self.install_depth(&parent_id, progress.clone(), depth + 1).await?;

        // The game jar is put on the classpath as versions/<child>/<child>.jar
        // (the official launcher does the same; NeoForge relies on the name).
        // A hard link costs no space; copy where links aren't possible.
        let jar = self.layout.client_jar(&child.id);
        let parent_jar = self.layout.client_jar(&base.version.id);
        if !jar.exists() {
            if let Some(dir) = jar.parent() {
                std::fs::create_dir_all(dir).map_err(|source| InstallError::Io { path: dir.to_path_buf(), source })?;
            }
            if std::fs::hard_link(&parent_jar, &jar).is_err() {
                std::fs::copy(&parent_jar, &jar).map_err(|source| InstallError::Io { path: jar.clone(), source })?;
            }
        }

        let mut jobs = Vec::new();
        if let Some(client) = base.version.client_download() {
            jobs.push(Job::new(&client.url, &jar).sha1(&client.sha1).size(client.size));
        }
        let child_libs = child.resolve_libraries(&self.env);
        jobs.extend(self.library_jobs(&child_libs));
        let mut summary = base.summary.clone();
        summary.version = child.id.clone();
        summary.libraries += child_libs.len();
        absorb(&mut summary, self.engine.download_all(jobs, progress).await)?;

        Ok(Installed {
            summary,
            version: child.merge_onto(base.version),
            asset_index_id: base.asset_index_id,
            asset_index: base.asset_index,
        })
    }

    fn library_jobs(&self, libraries: &[crate::version::ResolvedLibrary]) -> Vec<Job> {
        libraries.iter().filter_map(|lib| library_job(&self.layout, lib)).collect()
    }

    async fn install_vanilla(&self, id: &str, progress: Arc<Progress>) -> Result<Installed, InstallError> {
        let manifest = self.manifest().await?;
        let entry = manifest
            .find(id)
            .ok_or_else(|| InstallError::UnknownVersion(id.to_string()))?;
        let version = self.version_json(entry).await?;

        // Batch 1: client, libraries, logging config, asset index.
        let mut jobs = Vec::new();
        let client = version
            .client_download()
            .ok_or_else(|| InstallError::Missing(version.id.clone(), "client download"))?;
        jobs.push(
            Job::new(&client.url, self.layout.client_jar(&version.id))
                .sha1(&client.sha1)
                .size(client.size),
        );

        let libraries = version.resolve_libraries(&self.env);
        jobs.extend(self.library_jobs(&libraries));

        if let Some(cfg) = version.logging.as_ref().and_then(|l| l.client.as_ref()) {
            jobs.push(
                Job::new(&cfg.file.url, self.layout.log_config(&cfg.file.id))
                    .sha1(&cfg.file.sha1)
                    .size(cfg.file.size),
            );
        }

        let index_ref = version
            .asset_index
            .as_ref()
            .ok_or_else(|| InstallError::Missing(version.id.clone(), "asset index"))?;
        let index_path = self.layout.asset_index(&index_ref.id);
        jobs.push(Job::new(&index_ref.url, &index_path).sha1(&index_ref.sha1).size(index_ref.size));

        let mut summary = InstallSummary {
            version: version.id.clone(),
            libraries: libraries.len(),
            ..Default::default()
        };
        absorb(&mut summary, self.engine.download_all(jobs, progress.clone()).await)?;

        // Batch 2: asset objects.
        let index: AssetIndex = read_json(&index_path).await?;
        let objects = index.unique_objects();
        summary.assets = objects.len();
        let asset_jobs = objects
            .into_iter()
            .map(|o| {
                Job::new(o.url(), self.layout.asset_object(&o.rel_path()))
                    .sha1(&o.hash)
                    .size(o.size)
            })
            .collect();
        absorb(&mut summary, self.engine.download_all(asset_jobs, progress).await)?;
        Ok(Installed {
            summary,
            asset_index_id: index_ref.id.clone(),
            asset_index: index,
            version,
        })
    }
}

const MAVEN_CENTRAL: &str = "https://repo1.maven.org/maven2";

/// The download for a library, or `None` if it has no address and must
/// already be there.
///
/// Loader sites also host common libraries that Maven Central has. When the
/// checksum is known the source doesn't matter, so Central stands in if the
/// loader's site is down.
pub fn library_job(layout: &Layout, lib: &crate::version::ResolvedLibrary) -> Option<Job> {
    let Some(url) = &lib.url else {
        tracing::debug!(lib = %lib.coord.key(), "library has no download URL; it must already be present");
        return None;
    };
    let mut job = Job::new(url, layout.library(&lib.path));
    if let Some(sha1) = &lib.sha1 {
        job = job.sha1(sha1);
        if !url.starts_with("https://libraries.minecraft.net/") && !url.starts_with(MAVEN_CENTRAL) {
            job = job.mirror(format!("{MAVEN_CENTRAL}/{}", lib.coord.path()));
        }
    }
    job.size = lib.size;
    Some(job)
}

fn absorb(summary: &mut InstallSummary, report: BatchReport) -> Result<(), InstallError> {
    summary.downloaded += report.downloaded;
    summary.skipped += report.skipped;
    if let Some((_, first)) = report.failed.first() {
        return Err(InstallError::Failed {
            count: report.failed.len(),
            first: first.to_string(),
        });
    }
    Ok(())
}

async fn read_json<T: DeserializeOwned>(path: &Path) -> Result<T, InstallError> {
    let bytes = tokio::fs::read(path).await.map_err(|source| InstallError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    serde_json::from_slice(&bytes).map_err(|source| InstallError::Json {
        path: path.to_path_buf(),
        source,
    })
}
