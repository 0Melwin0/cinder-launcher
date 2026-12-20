//! Java runtimes: discover installed JVMs, probe their version/arch, and
//! install Mojang-managed runtimes.

mod discover;
mod probe;
mod runtime;

pub use discover::{candidates, discover, JAVA_EXE};
pub use probe::{parse_major, probe, JavaInstall};
pub use runtime::{platform_key, InstalledRuntime, RuntimeManager, RUNTIMES_URL};

use std::path::PathBuf;

#[derive(Debug, thiserror::Error)]
pub enum JavaError {
    #[error("could not run Java at {}: {reason}", path.display())]
    Probe { path: PathBuf, reason: String },
    #[error("Mojang provides no Java runtimes for this platform")]
    UnsupportedPlatform,
    #[error("Mojang has no runtime '{component}' for platform '{platform}'")]
    UnknownRuntime { component: String, platform: String },
    #[error("failed to download runtime file {}: {reason}", path.display())]
    RuntimeDownload { path: PathBuf, reason: String },
    #[error(transparent)]
    Download(#[from] launcher_download::DownloadError),
    #[error("I/O error at {}: {source}", path.display())]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("invalid JSON in {}: {source}", path.display())]
    Json {
        path: PathBuf,
        #[source]
        source: serde_json::Error,
    },
}
