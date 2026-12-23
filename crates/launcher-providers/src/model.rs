//! One content model for both services, so the UI and the mod manager never
//! care which one a project came from.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    Modrinth,
    CurseForge,
}

impl Provider {
    pub fn name(self) -> &'static str {
        match self {
            Provider::Modrinth => "Modrinth",
            Provider::CurseForge => "CurseForge",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "modrinth" | "mr" => Some(Self::Modrinth),
            "curseforge" | "cf" => Some(Self::CurseForge),
            _ => None,
        }
    }
}

/// What kind of content, which also decides the folder it goes in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ContentKind {
    #[default]
    Mod,
    ResourcePack,
    ShaderPack,
    /// Installed as a new instance, never into an existing one.
    Modpack,
}

impl ContentKind {
    pub fn folder(self) -> &'static str {
        match self {
            ContentKind::Mod => "mods",
            ContentKind::ResourcePack => "resourcepacks",
            ContentKind::ShaderPack => "shaderpacks",
            ContentKind::Modpack => "modpacks",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().replace(['-', '_', ' '], "").as_str() {
            "mod" | "mods" => Some(Self::Mod),
            "resourcepack" | "resourcepacks" | "texturepack" => Some(Self::ResourcePack),
            "shader" | "shaders" | "shaderpack" | "shaderpacks" => Some(Self::ShaderPack),
            "modpack" | "modpacks" | "pack" => Some(Self::Modpack),
            _ => None,
        }
    }
    /// Only mods are tied to a mod loader.
    pub fn uses_loader(self) -> bool {
        self == ContentKind::Mod
    }
    /// Mods and modpacks can be searched by loader. A Quilt player can use
    /// Fabric mods, but a Fabric pack makes a Fabric instance.
    pub fn loader_filter(self, loader: &str) -> Vec<String> {
        match self {
            ContentKind::Mod => crate::modrinth::accepted_loaders(loader),
            ContentKind::Modpack => vec![loader.to_string()],
            ContentKind::ResourcePack | ContentKind::ShaderPack => vec![],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SortBy {
    #[default]
    Relevance,
    Downloads,
    Updated,
    Newest,
    /// Modrinth: most followed. CurseForge: top rated.
    Follows,
}

/// A category to filter by, e.g. "Optimization" or "Adventure".
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Category {
    /// What the search API expects (Modrinth: the name; CurseForge: the id).
    pub id: String,
    pub name: String,
    /// Group heading, e.g. "Categories", "Features", "Resolution".
    pub group: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SearchQuery {
    pub text: String,
    pub kind: ContentKind,
    /// Only content for this Minecraft version.
    pub game_version: Option<String>,
    /// Only mods and modpacks for this loader (ignored for other kinds).
    pub loader: Option<String>,
    pub sort: SortBy,
    /// All of these categories (ids from [`Category::id`]).
    pub categories: Vec<String>,
    /// Leave out mods that only work on players' computers (Modrinth only).
    pub server: bool,
    pub offset: u32,
    /// Capped at 50 (both services' page limit).
    pub limit: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SearchHit {
    pub provider: Provider,
    pub id: String,
    pub slug: String,
    pub title: String,
    pub description: String,
    pub author: String,
    pub icon_url: Option<String>,
    pub downloads: u64,
    /// Modrinth followers (CurseForge has no public count: `None`).
    pub follows: Option<u64>,
    pub updated: String,
    pub categories: Vec<String>,
    pub kind: ContentKind,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SearchPage {
    pub hits: Vec<SearchHit>,
    pub offset: u32,
    pub total: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Project {
    pub provider: Provider,
    pub id: String,
    pub slug: String,
    pub title: String,
    pub description: String,
    /// Long description as plain text (markup removed; never rendered as HTML).
    pub body: String,
    pub author: String,
    pub icon_url: Option<String>,
    pub downloads: u64,
    pub categories: Vec<String>,
    pub kind: ContentKind,
    pub page_url: String,
    pub source_url: Option<String>,
    pub issues_url: Option<String>,
    pub license: Option<String>,
    pub game_versions: Vec<String>,
    pub loaders: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Channel {
    Release,
    Beta,
    Alpha,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DependencyKind {
    Required,
    Optional,
    Incompatible,
    /// Bundled inside the file already; nothing to install.
    Embedded,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Dependency {
    pub project_id: Option<String>,
    pub version_id: Option<String>,
    pub kind: DependencyKind,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VersionFile {
    /// `None`: the author doesn't allow downloads outside the website
    /// (CurseForge); the user has to download it themselves.
    pub url: Option<String>,
    pub filename: String,
    pub size: u64,
    pub sha1: Option<String>,
    /// Modrinth only; `.mrpack` files need it.
    #[serde(default)]
    pub sha512: Option<String>,
    pub primary: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ProjectVersion {
    pub provider: Provider,
    pub project_id: String,
    pub id: String,
    pub name: String,
    pub version_number: String,
    pub channel: Channel,
    pub game_versions: Vec<String>,
    pub loaders: Vec<String>,
    pub published: String,
    pub files: Vec<VersionFile>,
    pub dependencies: Vec<Dependency>,
    /// Where to get the file by hand when it can't be downloaded directly.
    pub page_url: String,
}

impl ProjectVersion {
    /// The file to install: the one marked primary, else the first.
    pub fn primary_file(&self) -> Option<&VersionFile> {
        self.files.iter().find(|f| f.primary).or_else(|| self.files.first())
    }
}

/// Which versions of a project fit an instance.
#[derive(Clone, Debug, Default)]
pub struct VersionFilter {
    pub game_version: Option<String>,
    /// Accepted loaders, any of (e.g. Quilt instances take Fabric mods too).
    pub loaders: Vec<String>,
}
