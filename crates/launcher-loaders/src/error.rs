use std::path::{Path, PathBuf};

#[derive(Debug, thiserror::Error)]
pub enum LoaderError {
    #[error(transparent)]
    Download(#[from] launcher_download::DownloadError),
    #[error(transparent)]
    Install(#[from] launcher_mc::InstallError),
    #[error("invalid JSON from {what}: {source}")]
    Json {
        what: String,
        #[source]
        source: serde_json::Error,
    },
    #[error("I/O error at {}: {source}", path.display())]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("cannot read installer {}: {reason}", path.display())]
    Zip { path: PathBuf, reason: String },
    #[error("{loader} {version} is not available for Minecraft {game}")]
    NotAvailable { loader: &'static str, version: String, game: String },
    #[error("{0}")]
    Invalid(String),
    #[error("installer step {step} failed (exit code {code:?}):\n{output}")]
    Processor { step: String, code: Option<i32>, output: String },
    #[error("installer step {step} produced {} with SHA-1 {actual}, expected {expected}", path.display())]
    ProcessorOutput { step: String, path: PathBuf, expected: String, actual: String },
}

impl LoaderError {
    /// The server said the thing doesn't exist (HTTP 400/404): e.g. a loader
    /// version that isn't built for this Minecraft version.
    pub fn is_not_found(&self) -> bool {
        matches!(
            self,
            LoaderError::Download(launcher_download::DownloadError::Status { status: 400 | 404, .. })
        )
    }

    pub(crate) fn io(path: impl AsRef<Path>, source: std::io::Error) -> Self {
        Self::Io { path: path.as_ref().to_path_buf(), source }
    }
}
