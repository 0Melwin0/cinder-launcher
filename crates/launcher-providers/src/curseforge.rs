//! CurseForge API v1 (`https://api.curseforge.com/v1`, Minecraft is game 432).
//!
//! Needs an API key from the CurseForge for Studios console. Keys may not be
//! published in source code, so none is built in: the user provides one.
//! Files whose authors turned off third-party distribution have no
//! `downloadUrl`; they're returned with `url: None` and must be fetched by
//! the user from the website (we never work around that).

use std::collections::HashMap;
use crate::model::*;
use crate::{enc, send_json, text, ProviderError};
use serde::Deserialize;
use std::sync::{Arc, RwLock};

const SERVICE: &str = "CurseForge";
const GAME_ID: u32 = 432;

/// CurseForge's file servers take the API key too (announced as required from
/// July 2026), in the same header as the API.
pub const FILE_DOMAIN: &str = "forgecdn.net";
pub const KEY_HEADER: &str = "x-api-key";

#[derive(Clone)]
pub struct CurseForge {
    http: reqwest::Client,
    base: String,
    key: Arc<RwLock<Option<String>>>,
}

impl CurseForge {
    pub fn new(http: reqwest::Client, key: Option<String>) -> Self {
        Self::with_base(http, "https://api.curseforge.com/v1", key)
    }

    pub fn with_base(http: reqwest::Client, base: &str, key: Option<String>) -> Self {
        let key = key.filter(|k| !k.trim().is_empty());
        Self { http, base: base.trim_end_matches('/').to_string(), key: Arc::new(RwLock::new(key)) }
    }

    pub fn set_key(&self, key: Option<String>) {
        *self.key.write().unwrap() = key.filter(|k| !k.trim().is_empty()).map(|k| k.trim().to_string());
    }

    pub fn key(&self) -> Option<String> {
        self.key.read().unwrap().clone()
    }

    pub fn has_key(&self) -> bool {
        self.key.read().unwrap().is_some()
    }

    fn request(&self, method: reqwest::Method, path: &str) -> Result<reqwest::RequestBuilder, ProviderError> {
        let key = self.key.read().unwrap().clone().ok_or(ProviderError::MissingApiKey)?;
        Ok(self
            .http
            .request(method, format!("{}{path}", self.base))
            .header(KEY_HEADER, key)
            .header("accept", "application/json"))
    }

    async fn get<T: serde::de::DeserializeOwned>(&self, path: &str) -> Result<T, ProviderError> {
        send_json(SERVICE, path, self.request(reqwest::Method::GET, path)?).await
    }

    pub async fn search(&self, q: &SearchQuery) -> Result<SearchPage, ProviderError> {
        let limit = q.limit.clamp(1, 50);
        // CurseForge refuses index + pageSize beyond 10,000.
        let offset = q.offset.min(10_000 - limit);
        let sort = match q.sort {
            SortBy::Relevance => 2, // Popularity: CurseForge has no relevance order
            SortBy::Downloads => 6,
            SortBy::Updated => 3,
            SortBy::Newest => 11,
            SortBy::Follows => 12, // rating
        };
        let mut path = format!(
            "/mods/search?gameId={GAME_ID}&classId={}&searchFilter={}&sortField={sort}&sortOrder=desc&index={offset}&pageSize={limit}",
            class_id(q.kind),
            enc(&q.text)
        );
        if let Some(v) = q.game_version.as_deref().filter(|v| !v.is_empty()) {
            path.push_str(&format!("&gameVersion={}", enc(v)));
        }
        let cats: Vec<u64> = q.categories.iter().filter_map(|c| c.parse().ok()).take(10).collect();
        if !cats.is_empty() {
            path.push_str(&format!("&categoryIds={}", enc(&serde_json::to_string(&cats).expect("serializable"))));
        }
        if matches!(q.kind, ContentKind::Mod | ContentKind::Modpack) {
            if let Some(t) = q.loader.as_deref().and_then(loader_type) {
                path.push_str(&format!("&modLoaderType={t}"));
            }
        }
        let r: Paged<Vec<RawMod>> = self.get(&path).await?;
        Ok(SearchPage {
            offset: r.pagination.index,
            total: r.pagination.total_count.min(10_000),
            hits: r
                .data
                .into_iter()
                .map(|m| SearchHit {
                    provider: Provider::CurseForge,
                    kind: q.kind,
                    id: m.id.to_string(),
                    author: m.authors.first().map(|a| a.name.clone()).unwrap_or_default(),
                    icon_url: m.logo.as_ref().map(|l| l.thumbnail_url.clone()).filter(|u| !u.is_empty()),
                    categories: m.categories.iter().map(|c| c.name.clone()).collect(),
                    slug: m.slug,
                    title: m.name,
                    description: m.summary,
                    downloads: m.download_count as u64,
                    follows: None,
                    updated: m.date_modified,
                })
                .collect(),
        })
    }

    /// Categories for a content kind (only those of this class, not the class itself).
    pub async fn categories(&self, kind: ContentKind) -> Result<Vec<Category>, ProviderError> {
        let class = class_id(kind);
        let r: Data<Vec<RawCategoryFull>> = self.get(&format!("/categories?gameId={GAME_ID}&classId={class}")).await?;
        let mut out: Vec<Category> = r
            .data
            .into_iter()
            .filter(|c| !c.is_class.unwrap_or(false) && c.class_id.is_none_or(|id| id == class))
            .map(|c| Category { id: c.id.to_string(), name: c.name, group: "Categories".into() })
            .collect();
        out.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(out)
    }

    async fn raw_mod(&self, id: &str) -> Result<RawMod, ProviderError> {
        Ok(self.get::<Data<RawMod>>(&format!("/mods/{}", enc(id))).await?.data)
    }

    pub async fn project(&self, id: &str) -> Result<Project, ProviderError> {
        let m = self.raw_mod(id).await?;
        let body = self
            .get::<Data<String>>(&format!("/mods/{}/description", m.id))
            .await
            .map(|d| text::plain_text(&d.data))
            .unwrap_or_default();
        let mut game_versions: Vec<String> = Vec::new();
        let mut loaders: Vec<String> = Vec::new();
        for f in &m.latest_files_indexes {
            if !game_versions.contains(&f.game_version) {
                game_versions.push(f.game_version.clone());
            }
            if let Some(l) = f.mod_loader.and_then(loader_name) {
                if !loaders.iter().any(|x| x == l) {
                    loaders.push(l.to_string());
                }
            }
        }
        Ok(Project {
            provider: Provider::CurseForge,
            id: m.id.to_string(),
            kind: kind_of(m.class_id),
            page_url: m.links.website_url.clone().unwrap_or_default(),
            source_url: m.links.source_url.clone().filter(|s| !s.is_empty()),
            issues_url: m.links.issues_url.clone().filter(|s| !s.is_empty()),
            author: m.authors.first().map(|a| a.name.clone()).unwrap_or_default(),
            icon_url: m.logo.as_ref().map(|l| l.thumbnail_url.clone()).filter(|u| !u.is_empty()),
            categories: m.categories.iter().map(|c| c.name.clone()).collect(),
            downloads: m.download_count as u64,
            license: None,
            slug: m.slug,
            title: m.name,
            description: m.summary,
            body,
            game_versions,
            loaders,
        })
    }

    pub async fn versions(&self, project: &str, filter: &VersionFilter) -> Result<Vec<ProjectVersion>, ProviderError> {
        let m = self.raw_mod(project).await?;
        let site = m.links.website_url.clone().unwrap_or_default();
        let mut out = Vec::new();
        let mut index = 0u32;
        // Loader filtering happens here, not on the server, so that a Quilt
        // instance also sees Fabric files.
        loop {
            let mut path = format!("/mods/{}/files?index={index}&pageSize=50", m.id);
            if let Some(v) = &filter.game_version {
                path.push_str(&format!("&gameVersion={}", enc(v)));
            }
            let page: Paged<Vec<RawFile>> = self.get(&path).await?;
            let n = page.data.len() as u32;
            out.extend(page.data.into_iter().map(|f| f.into_model(&site)));
            index += n;
            if n == 0 || index >= page.pagination.total_count || index >= 500 {
                break;
            }
        }
        let wanted_kind = kind_of(m.class_id);
        out.retain(|v| {
            let game_ok = filter.game_version.as_ref().is_none_or(|g| v.game_versions.contains(g));
            // Files list loaders as tags; many packs have none.
            let loader_ok = !matches!(wanted_kind, ContentKind::Mod | ContentKind::Modpack)
                || filter.loaders.is_empty()
                || v.loaders.is_empty()
                || v.loaders.iter().any(|l| filter.loaders.contains(l));
            game_ok && loader_ok
        });
        out.sort_by(|a, b| b.published.cmp(&a.published));
        Ok(out)
    }

    pub async fn version(&self, project: &str, file: &str) -> Result<ProjectVersion, ProviderError> {
        let m = self.raw_mod(project).await?;
        let f: Data<RawFile> = self.get(&format!("/mods/{}/files/{}", m.id, enc(file))).await?;
        Ok(f.data.into_model(&m.links.website_url.unwrap_or_default()))
    }

    /// Identify files by CurseForge fingerprint ([`crate::murmur::fingerprint`]).
    /// Returns fingerprint → the matching file.
    /// Files by id (CurseForge modpack manifests list only ids). Also returns
    /// each file's project class, which says where the file belongs.
    pub async fn pack_files(&self, file_ids: &[u64]) -> Result<Vec<PackFileInfo>, ProviderError> {
        let mut out = Vec::new();
        for chunk in file_ids.chunks(500) {
            let req = self.request(reqwest::Method::POST, "/mods/files")?.json(&serde_json::json!({ "fileIds": chunk }));
            let r: Data<Vec<RawFile>> = send_json(SERVICE, "/mods/files", req).await?;
            out.extend(r.data);
        }
        let mut mod_ids: Vec<u64> = out.iter().map(|f| f.mod_id).collect();
        mod_ids.sort_unstable();
        mod_ids.dedup();
        let mut mods: HashMap<u64, (Option<u32>, String, String, Option<String>)> = HashMap::new();
        for chunk in mod_ids.chunks(500) {
            let req = self.request(reqwest::Method::POST, "/mods")?.json(&serde_json::json!({ "modIds": chunk }));
            let r: Data<Vec<RawMod>> = send_json(SERVICE, "/mods", req).await?;
            for m in r.data {
                mods.insert(m.id, (m.class_id, m.name, m.links.website_url.unwrap_or_default(), m.logo.map(|l| l.thumbnail_url).filter(|u| !u.is_empty())));
            }
        }
        Ok(out
            .into_iter()
            .map(|f| {
                let (class, title, site, icon_url) = mods.get(&f.mod_id).cloned().unwrap_or_default();
                let kind = match class {
                    Some(12) => Some(ContentKind::ResourcePack),
                    Some(6552) => Some(ContentKind::ShaderPack),
                    Some(6) | None => Some(ContentKind::Mod),
                    // Worlds, plugins and other classes don't go in a known folder.
                    Some(_) => None,
                };
                PackFileInfo { kind, title, icon_url, version: f.into_model(&site) }
            })
            .collect())
    }

    pub async fn files_by_fingerprint(&self, fingerprints: &[u32]) -> Result<Vec<(u32, ProjectVersion)>, ProviderError> {
        if fingerprints.is_empty() {
            return Ok(vec![]);
        }
        let path = format!("/fingerprints/{GAME_ID}");
        let req = self.request(reqwest::Method::POST, &path)?.json(&serde_json::json!({ "fingerprints": fingerprints }));
        let r: Data<RawFingerprints> = send_json(SERVICE, &path, req).await?;
        Ok(r.data
            .exact_matches
            .into_iter()
            .map(|m| (m.file.file_fingerprint, m.file.into_model("")))
            .collect())
    }
}

fn class_id(kind: ContentKind) -> u32 {
    match kind {
        ContentKind::Mod => 6,
        ContentKind::ResourcePack => 12,
        ContentKind::ShaderPack => 6552,
        ContentKind::Modpack => 4471,
    }
}

fn kind_of(class_id: Option<u32>) -> ContentKind {
    match class_id {
        Some(12) => ContentKind::ResourcePack,
        Some(6552) => ContentKind::ShaderPack,
        _ => ContentKind::Mod,
    }
}

fn loader_type(loader: &str) -> Option<u32> {
    match loader {
        "forge" => Some(1),
        "fabric" => Some(4),
        "quilt" => Some(5),
        "neoforge" => Some(6),
        _ => None,
    }
}

fn loader_name(t: u32) -> Option<&'static str> {
    match t {
        1 => Some("forge"),
        4 => Some("fabric"),
        5 => Some("quilt"),
        6 => Some("neoforge"),
        _ => None,
    }
}

#[derive(Deserialize)]
struct Data<T> {
    data: T,
}

/// CurseForge sends `null` for many fields that are usually present (an empty
/// summary, a mod without authors listed, ...). Read `null` as the default value.
fn nullable<'de, D, T>(d: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Ok(Option::<T>::deserialize(d)?.unwrap_or_default())
}

/// A file named in a CurseForge modpack manifest.
#[derive(Clone, Debug)]
pub struct PackFileInfo {
    /// Where it goes; `None` for project classes with no folder.
    pub kind: Option<ContentKind>,
    pub title: String,
    pub icon_url: Option<String>,
    pub version: ProjectVersion,
}

#[derive(Deserialize)]
struct Paged<T> {
    data: T,
    pagination: Pagination,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Pagination {
    #[serde(default, deserialize_with = "nullable")]
    index: u32,
    #[serde(default, deserialize_with = "nullable")]
    total_count: u32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawMod {
    id: u64,
    #[serde(default, deserialize_with = "nullable")]
    name: String,
    #[serde(default, deserialize_with = "nullable")]
    slug: String,
    #[serde(default, deserialize_with = "nullable")]
    summary: String,
    #[serde(default, deserialize_with = "nullable")]
    download_count: f64,
    #[serde(default, deserialize_with = "nullable")]
    date_modified: String,
    logo: Option<RawLogo>,
    #[serde(default, deserialize_with = "nullable")]
    authors: Vec<RawAuthor>,
    #[serde(default, deserialize_with = "nullable")]
    categories: Vec<RawCategory>,
    class_id: Option<u32>,
    #[serde(default, deserialize_with = "nullable")]
    links: RawLinks,
    #[serde(default, deserialize_with = "nullable")]
    latest_files_indexes: Vec<RawFileIndex>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawLogo {
    #[serde(default, deserialize_with = "nullable")]
    thumbnail_url: String,
}

#[derive(Deserialize)]
struct RawAuthor {
    #[serde(default, deserialize_with = "nullable")]
    name: String,
}

#[derive(Deserialize)]
struct RawCategory {
    #[serde(default, deserialize_with = "nullable")]
    name: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawCategoryFull {
    id: u64,
    #[serde(default, deserialize_with = "nullable")]
    name: String,
    is_class: Option<bool>,
    class_id: Option<u32>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct RawLinks {
    website_url: Option<String>,
    source_url: Option<String>,
    issues_url: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawFileIndex {
    #[serde(default, deserialize_with = "nullable")]
    game_version: String,
    mod_loader: Option<u32>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawFile {
    id: u64,
    mod_id: u64,
    #[serde(default, deserialize_with = "nullable")]
    display_name: String,
    #[serde(default, deserialize_with = "nullable")]
    file_name: String,
    #[serde(default, deserialize_with = "nullable")]
    release_type: u32,
    #[serde(default, deserialize_with = "nullable")]
    file_date: String,
    #[serde(default, deserialize_with = "nullable")]
    file_length: u64,
    download_url: Option<String>,
    #[serde(default, deserialize_with = "nullable")]
    game_versions: Vec<String>,
    #[serde(default, deserialize_with = "nullable")]
    hashes: Vec<RawHash>,
    #[serde(default, deserialize_with = "nullable")]
    dependencies: Vec<RawDependency>,
    #[serde(default, deserialize_with = "nullable")]
    file_fingerprint: u32,
}

#[derive(Deserialize)]
struct RawHash {
    #[serde(default, deserialize_with = "nullable")]
    value: String,
    #[serde(default, deserialize_with = "nullable")]
    algo: u32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawDependency {
    mod_id: u64,
    relation_type: u32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawFingerprints {
    #[serde(default, deserialize_with = "nullable")]
    exact_matches: Vec<RawMatch>,
}

#[derive(Deserialize)]
struct RawMatch {
    file: RawFile,
}

impl RawFile {
    fn into_model(self, site: &str) -> ProjectVersion {
        let mut game_versions = Vec::new();
        let mut loaders = Vec::new();
        for tag in &self.game_versions {
            let lower = tag.to_ascii_lowercase();
            if matches!(lower.as_str(), "forge" | "fabric" | "quilt" | "neoforge") {
                loaders.push(lower);
            } else if tag.starts_with(|c: char| c.is_ascii_digit()) {
                game_versions.push(tag.clone());
            }
        }
        let page_url = if site.is_empty() { String::new() } else { format!("{}/download/{}", site.trim_end_matches('/'), self.id) };
        ProjectVersion {
            provider: Provider::CurseForge,
            project_id: self.mod_id.to_string(),
            id: self.id.to_string(),
            name: self.display_name.clone(),
            version_number: if self.display_name.is_empty() { self.file_name.clone() } else { self.display_name },
            channel: match self.release_type {
                2 => Channel::Beta,
                3 => Channel::Alpha,
                _ => Channel::Release,
            },
            game_versions,
            loaders,
            published: self.file_date,
            files: vec![VersionFile {
                url: self.download_url.filter(|u| !u.is_empty()),
                filename: self.file_name,
                size: self.file_length,
                sha1: self.hashes.iter().find(|h| h.algo == 1).map(|h| h.value.to_ascii_lowercase()),
                sha512: None,
                primary: true,
            }],
            dependencies: self
                .dependencies
                .into_iter()
                .filter_map(|d| {
                    let kind = match d.relation_type {
                        3 => DependencyKind::Required,
                        2 => DependencyKind::Optional,
                        5 => DependencyKind::Incompatible,
                        1 | 6 => DependencyKind::Embedded,
                        _ => return None, // 4 = tool, not installed into the game
                    };
                    Some(Dependency { project_id: Some(d.mod_id.to_string()), version_id: None, kind })
                })
                .collect(),
            page_url,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nulls_in_replies_are_tolerated() {
        let json = r#"{"data":[{"id":238222,"name":"JEI","slug":"jei","summary":null,"downloadCount":1.5e8,
            "dateModified":"2026-12-01T00:00:00Z","logo":{"thumbnailUrl":null},"authors":[{"name":null}],
            "categories":null,"classId":6,"links":{"websiteUrl":"https://www.curseforge.com/minecraft/mc-mods/jei","wikiUrl":null,"issuesUrl":null,"sourceUrl":null},
            "latestFilesIndexes":[{"gameVersion":"1.21.1","modLoader":null}]}],
            "pagination":{"index":0,"pageSize":1,"resultCount":1,"totalCount":null}}"#;
        let r: Paged<Vec<RawMod>> = serde_json::from_str(json).unwrap();
        assert_eq!(r.data[0].summary, "");
        assert_eq!(r.pagination.total_count, 0);
        let f: RawFile = serde_json::from_str(
            r#"{"id":1,"modId":2,"displayName":null,"fileName":"a.jar","releaseType":1,"fileDate":null,"fileLength":5,
                "downloadUrl":null,"gameVersions":null,"hashes":[{"value":"ab","algo":1}],"dependencies":null,"fileFingerprint":7}"#,
        )
        .unwrap();
        assert!(f.download_url.is_none() && f.game_versions.is_empty());
    }
}
