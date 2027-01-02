//! Modrinth API v2 (`https://api.modrinth.com/v2`). No key; a unique
//! User-Agent is required; 300 requests/minute per IP.

use crate::model::*;
use crate::{enc, send_json, text, ProviderError};
use serde::Deserialize;
use std::collections::HashMap;

const SERVICE: &str = "Modrinth";

#[derive(Clone)]
pub struct Modrinth {
    http: reqwest::Client,
    base: String,
}

impl Modrinth {
    pub fn new(http: reqwest::Client) -> Self {
        Self::with_base(http, "https://api.modrinth.com/v2")
    }

    pub fn with_base(http: reqwest::Client, base: &str) -> Self {
        Self { http, base: base.trim_end_matches('/').to_string() }
    }

    async fn get<T: serde::de::DeserializeOwned>(&self, path: &str) -> Result<T, ProviderError> {
        send_json(SERVICE, path, self.http.get(format!("{}{path}", self.base))).await
    }

    pub async fn search(&self, q: &SearchQuery) -> Result<SearchPage, ProviderError> {
        let mut facets: Vec<Vec<String>> = vec![vec![format!("project_type:{}", project_type(q.kind))]];
        if let Some(v) = q.game_version.as_deref().filter(|v| !v.is_empty()) {
            facets.push(vec![format!("versions:{v}")]);
        }
        let loaders = q.loader.as_deref().filter(|l| !l.is_empty()).map(|l| q.kind.loader_filter(l)).unwrap_or_default();
        if !loaders.is_empty() {
            facets.push(loaders.into_iter().map(|l| format!("categories:{l}")).collect());
        }
        for c in q.categories.iter().filter(|c| !c.is_empty()).take(10) {
            facets.push(vec![format!("categories:{c}")]);
        }
        if q.server {
            facets.push(vec!["server_side:required".into(), "server_side:optional".into()]);
        }
        let index = match q.sort {
            SortBy::Relevance => "relevance",
            SortBy::Downloads => "downloads",
            SortBy::Updated => "updated",
            SortBy::Newest => "newest",
            SortBy::Follows => "follows",
        };
        let limit = q.limit.clamp(1, 50);
        let path = format!(
            "/search?query={}&facets={}&index={index}&offset={}&limit={limit}",
            enc(&q.text),
            enc(&serde_json::to_string(&facets).expect("serializable")),
            q.offset
        );
        let r: RawSearch = self.get(&path).await?;
        Ok(SearchPage {
            hits: r
                .hits
                .into_iter()
                .map(|h| SearchHit {
                    provider: Provider::Modrinth,
                    kind: q.kind,
                    id: h.project_id,
                    slug: h.slug,
                    title: h.title,
                    description: h.description,
                    author: h.author,
                    icon_url: h.icon_url.filter(|u| !u.is_empty()),
                    downloads: h.downloads,
                    follows: Some(h.follows),
                    updated: h.date_modified,
                    categories: h.display_categories.unwrap_or(h.categories),
                })
                .collect(),
            offset: r.offset,
            total: r.total_hits,
        })
    }

    pub async fn project(&self, id: &str) -> Result<Project, ProviderError> {
        let p: RawProject = self.get(&format!("/project/{}", enc(id))).await?;
        // The owner's name lives on the team; a failure here only loses the byline.
        let author = self
            .get::<Vec<RawMember>>(&format!("/project/{}/members", enc(&p.id)))
            .await
            .ok()
            .and_then(|m| {
                m.iter()
                    .find(|m| m.role.eq_ignore_ascii_case("owner"))
                    .or(m.first())
                    .map(|m| m.user.username.clone())
            })
            .unwrap_or_default();
        let kind = kind_of(&p.project_type);
        Ok(Project {
            provider: Provider::Modrinth,
            page_url: format!("https://modrinth.com/{}/{}", p.project_type, p.slug),
            id: p.id,
            slug: p.slug,
            title: p.title,
            description: p.description,
            body: text::plain_text(&p.body),
            author,
            icon_url: p.icon_url.filter(|u| !u.is_empty()),
            downloads: p.downloads,
            categories: p.categories,
            kind,
            source_url: p.source_url,
            issues_url: p.issues_url,
            license: p.license.map(|l| if l.name.is_empty() { l.id } else { l.name }),
            game_versions: p.game_versions,
            loaders: p.loaders,
        })
    }

    pub async fn versions(&self, project: &str, filter: &VersionFilter) -> Result<Vec<ProjectVersion>, ProviderError> {
        let mut path = format!("/project/{}/version?include_changelog=false", enc(project));
        if !filter.loaders.is_empty() {
            path.push_str(&format!("&loaders={}", enc(&serde_json::to_string(&filter.loaders).expect("serializable"))));
        }
        if let Some(v) = &filter.game_version {
            path.push_str(&format!("&game_versions={}", enc(&serde_json::to_string(&[v]).expect("serializable"))));
        }
        let list: Vec<RawVersion> = self.get(&path).await?;
        // Modrinth ignores the loader for modpacks, so check it here as well.
        let known = |l: &String| matches!(l.as_str(), "fabric" | "quilt" | "forge" | "neoforge");
        Ok(list
            .into_iter()
            .map(RawVersion::into_model)
            .filter(|v| filter.loaders.is_empty() || !v.loaders.iter().any(known) || v.loaders.iter().any(|l| filter.loaders.contains(l)))
            .collect())
    }

    pub async fn version(&self, id: &str) -> Result<ProjectVersion, ProviderError> {
        let v: RawVersion = self.get(&format!("/version/{}", enc(id))).await?;
        Ok(v.into_model())
    }

    /// Identify files by SHA-1. Unknown hashes are simply missing from the map.
    pub async fn versions_by_hash(&self, sha1s: &[String]) -> Result<HashMap<String, ProjectVersion>, ProviderError> {
        if sha1s.is_empty() {
            return Ok(HashMap::new());
        }
        let body = serde_json::json!({ "hashes": sha1s, "algorithm": "sha1" });
        let req = self.http.post(format!("{}/version_files", self.base)).json(&body);
        let m: HashMap<String, RawVersion> = send_json(SERVICE, "/version_files", req).await?;
        Ok(m.into_iter().map(|(h, v)| (h.to_ascii_lowercase(), v.into_model())).collect())
    }

    /// Newest version fitting `filter` for each installed file (by SHA-1).
    pub async fn latest_by_hash(&self, sha1s: &[String], filter: &VersionFilter) -> Result<HashMap<String, ProjectVersion>, ProviderError> {
        if sha1s.is_empty() {
            return Ok(HashMap::new());
        }
        let mut body = serde_json::json!({ "hashes": sha1s, "algorithm": "sha1" });
        if !filter.loaders.is_empty() {
            body["loaders"] = serde_json::json!(filter.loaders);
        }
        if let Some(v) = &filter.game_version {
            body["game_versions"] = serde_json::json!([v]);
        }
        let req = self.http.post(format!("{}/version_files/update", self.base)).json(&body);
        let m: HashMap<String, RawVersion> = send_json(SERVICE, "/version_files/update", req).await?;
        Ok(m.into_iter().map(|(h, v)| (h.to_ascii_lowercase(), v.into_model())).collect())
    }

    /// Filterable categories for a content kind (loaders are not categories).
    pub async fn categories(&self, kind: ContentKind) -> Result<Vec<Category>, ProviderError> {
        let list: Vec<RawCategoryTag> = self.get("/tag/category").await?;
        let want = project_type(kind);
        let mut out: Vec<Category> = list
            .into_iter()
            .filter(|c| c.project_type == want)
            .map(|c| Category { group: title_case(&c.header), name: title_case(&c.name), id: c.name })
            .collect();
        out.sort_by(|a, b| (a.group != "Categories", &a.group, &a.name).cmp(&(b.group != "Categories", &b.group, &b.name)));
        Ok(out)
    }

    /// Title and icon for many projects at once.
    pub async fn projects_brief(&self, ids: &[String]) -> Result<Vec<(String, String, Option<String>)>, ProviderError> {
        if ids.is_empty() {
            return Ok(vec![]);
        }
        let list: Vec<RawProject> = self
            .get(&format!("/projects?ids={}", enc(&serde_json::to_string(ids).expect("serializable"))))
            .await?;
        Ok(list.into_iter().map(|p| (p.id, p.title, p.icon_url.filter(|u| !u.is_empty()))).collect())
    }

    /// Enough about many projects to suggest them as mods.
    pub async fn mod_cards(&self, ids: &[String]) -> Result<Vec<ModCard>, ProviderError> {
        let mut out = Vec::new();
        for chunk in ids.chunks(100) {
            let list: Vec<RawProject> = self.get(&format!("/projects?ids={}", enc(&serde_json::to_string(chunk).expect("serializable")))).await?;
            out.extend(list.into_iter().map(|p| ModCard {
                is_mod: p.project_type == "mod",
                library: p.categories.iter().any(|c| c == "library"),
                on_client: runs_on(&p.client_side),
                on_server: runs_on(&p.server_side),
                id: p.id,
                slug: p.slug,
                title: p.title,
                description: p.description,
                icon_url: p.icon_url.filter(|u| !u.is_empty()),
                downloads: p.downloads,
                game_versions: p.game_versions,
                loaders: p.loaders,
            }));
        }
        Ok(out)
    }

    /// Whether projects run on servers: `Some(false)` for client-only ones,
    /// `None` when their authors didn't say.
    pub async fn projects_on_servers(&self, ids: &[String]) -> Result<Vec<(String, Option<bool>)>, ProviderError> {
        let mut out = Vec::new();
        for chunk in ids.chunks(100) {
            let list: Vec<RawProject> = self.get(&format!("/projects?ids={}", enc(&serde_json::to_string(chunk).expect("serializable")))).await?;
            out.extend(list.into_iter().map(|p| (p.id, runs_on(&p.server_side))));
        }
        Ok(out)
    }
}

/// What [`Modrinth::mod_cards`] says about a project.
#[derive(Clone, Debug)]
pub struct ModCard {
    pub id: String,
    pub slug: String,
    pub title: String,
    pub description: String,
    pub icon_url: Option<String>,
    pub downloads: u64,
    pub is_mod: bool,
    /// Only there for other mods; does nothing by itself.
    pub library: bool,
    /// `None`: its author didn't say.
    pub on_client: Option<bool>,
    pub on_server: Option<bool>,
    pub game_versions: Vec<String>,
    pub loaders: Vec<String>,
}

fn runs_on(side: &str) -> Option<bool> {
    match side {
        "unsupported" => Some(false),
        "required" | "optional" => Some(true),
        _ => None,
    }
}

fn project_type(kind: ContentKind) -> &'static str {
    match kind {
        ContentKind::Mod => "mod",
        ContentKind::ResourcePack => "resourcepack",
        ContentKind::ShaderPack => "shader",
        ContentKind::Modpack => "modpack",
    }
}

fn kind_of(project_type: &str) -> ContentKind {
    match project_type {
        "resourcepack" => ContentKind::ResourcePack,
        "shader" => ContentKind::ShaderPack,
        "modpack" => ContentKind::Modpack,
        _ => ContentKind::Mod,
    }
}

/// Loaders whose mods run on `loader`: Quilt also loads Fabric mods.
pub fn accepted_loaders(loader: &str) -> Vec<String> {
    match loader {
        "quilt" => vec!["quilt".into(), "fabric".into()],
        other => vec![other.to_string()],
    }
}

#[derive(Deserialize)]
struct RawCategoryTag {
    name: String,
    project_type: String,
    #[serde(default)]
    header: String,
}

fn title_case(s: &str) -> String {
    s.split(['-', '_', ' '])
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut c = w.chars();
            c.next().map(|f| f.to_uppercase().chain(c).collect::<String>()).unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[derive(Deserialize)]
struct RawSearch {
    hits: Vec<RawHit>,
    offset: u32,
    total_hits: u32,
}

#[derive(Deserialize)]
struct RawHit {
    project_id: String,
    slug: String,
    title: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    author: String,
    icon_url: Option<String>,
    #[serde(default)]
    downloads: u64,
    #[serde(default)]
    follows: u64,
    #[serde(default)]
    date_modified: String,
    #[serde(default)]
    categories: Vec<String>,
    display_categories: Option<Vec<String>>,
}

#[derive(Deserialize)]
struct RawProject {
    id: String,
    slug: String,
    title: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    body: String,
    icon_url: Option<String>,
    #[serde(default)]
    downloads: u64,
    #[serde(default)]
    categories: Vec<String>,
    #[serde(default)]
    project_type: String,
    #[serde(default)]
    client_side: String,
    #[serde(default)]
    server_side: String,
    source_url: Option<String>,
    issues_url: Option<String>,
    license: Option<RawLicense>,
    #[serde(default)]
    game_versions: Vec<String>,
    #[serde(default)]
    loaders: Vec<String>,
}

#[derive(Deserialize)]
struct RawLicense {
    id: String,
    #[serde(default)]
    name: String,
}

#[derive(Deserialize)]
struct RawMember {
    #[serde(default)]
    role: String,
    user: RawUser,
}

#[derive(Deserialize)]
struct RawUser {
    username: String,
}

#[derive(Deserialize)]
struct RawVersion {
    id: String,
    project_id: String,
    #[serde(default)]
    name: String,
    version_number: String,
    #[serde(default)]
    version_type: String,
    #[serde(default)]
    game_versions: Vec<String>,
    #[serde(default)]
    loaders: Vec<String>,
    #[serde(default)]
    date_published: String,
    #[serde(default)]
    files: Vec<RawFile>,
    #[serde(default)]
    dependencies: Vec<RawDependency>,
}

#[derive(Deserialize)]
struct RawFile {
    url: String,
    filename: String,
    #[serde(default)]
    size: u64,
    #[serde(default)]
    primary: bool,
    #[serde(default)]
    hashes: HashMap<String, String>,
}

#[derive(Deserialize)]
struct RawDependency {
    version_id: Option<String>,
    project_id: Option<String>,
    dependency_type: String,
}

impl RawVersion {
    fn into_model(self) -> ProjectVersion {
        ProjectVersion {
            provider: Provider::Modrinth,
            page_url: format!("https://modrinth.com/project/{}/version/{}", self.project_id, self.id),
            project_id: self.project_id,
            id: self.id,
            name: self.name,
            version_number: self.version_number,
            channel: match self.version_type.as_str() {
                "beta" => Channel::Beta,
                "alpha" => Channel::Alpha,
                _ => Channel::Release,
            },
            game_versions: self.game_versions,
            loaders: self.loaders,
            published: self.date_published,
            files: self
                .files
                .into_iter()
                .map(|f| VersionFile {
                    url: Some(f.url),
                    filename: f.filename,
                    size: f.size,
                    sha1: f.hashes.get("sha1").map(|s| s.to_ascii_lowercase()),
                    sha512: f.hashes.get("sha512").map(|s| s.to_ascii_lowercase()),
                    primary: f.primary,
                })
                .collect(),
            dependencies: self
                .dependencies
                .into_iter()
                .map(|d| Dependency {
                    project_id: d.project_id,
                    version_id: d.version_id,
                    kind: match d.dependency_type.as_str() {
                        "required" => DependencyKind::Required,
                        "incompatible" => DependencyKind::Incompatible,
                        "embedded" => DependencyKind::Embedded,
                        _ => DependencyKind::Optional,
                    },
                })
                .collect(),
        }
    }
}
