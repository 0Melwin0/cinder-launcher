//! Minecraft (Mojang) metadata: version manifest, version JSON, rules,
//! library and native resolution, asset indexes and vanilla installation.

pub mod assets;
pub mod install;
pub mod layout;
pub mod location;
pub mod manifest;
pub mod maven;
pub mod rules;
pub mod version;

pub use install::{library_job, InstallError, InstallSummary, Installed, Installer};
pub use layout::Layout;
pub use manifest::{ManifestEntry, VersionManifest};
pub use rules::Environment;
pub use version::{ResolvedLibrary, VersionJson};
