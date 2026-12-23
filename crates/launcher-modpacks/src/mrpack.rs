//! Modrinth's `.mrpack` format: a zip with `modrinth.index.json`, plus
//! `overrides/` and `client-overrides/` folders copied over the game folder.
//! <https://support.modrinth.com/en/articles/8802351-modrinth-modpack-format-mrpack>

use crate::{rel_key, safe_rel, PackError, PackFile, PackFormat, PackInfo, PackLoader, ZipOverrides};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};

/// Hosts the format allows downloads from. Others still install, but are
/// listed so the player can decide.
pub(crate) const ALLOWED_HOSTS: &[&str] = &["cdn.modrinth.com", "github.com", "raw.githubusercontent.com", "gitlab.com"];

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Index {
    pub format_version: u32,
    pub game: String,
    pub version_id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    pub files: Vec<IndexFile>,
    pub dependencies: BTreeMap<String, String>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct IndexFile {
    pub path: String,
    pub hashes: HashMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env: Option<Env>,
    pub downloads: Vec<String>,
    pub file_size: u64,
}

#[derive(Deserialize, Serialize)]
pub(crate) struct Env {
    pub client: String,
    pub server: String,
}

pub(crate) fn host_of(url: &str) -> Option<&str> {
    let rest = url.strip_prefix("https://")?;
    Some(rest.split(['/', '?', '#']).next().unwrap_or(rest).split(':').next().unwrap_or(rest))
}

/// Add the URL's host to `foreign` if the format doesn't allow it.
pub(crate) fn note_host(url: &str, foreign: &mut Vec<String>) {
    if let Some(h) = host_of(url) {
        if !ALLOWED_HOSTS.contains(&h) && !foreign.iter().any(|x| x == h) {
            foreign.push(h.to_string());
        }
    }
}

pub(crate) fn parse(bytes: &[u8], names: ZipOverrides) -> Result<PackInfo, PackError> {
    let index: Index = serde_json::from_slice(bytes).map_err(|e| PackError::Format(format!("modrinth.index.json: {e}")))?;
    if index.format_version != 1 {
        return Err(PackError::Format(format!("unsupported .mrpack format version {}", index.format_version)));
    }
    if index.game != "minecraft" {
        return Err(PackError::Format(format!("this pack is for {}, not Minecraft", index.game)));
    }
    let game_version = index
        .dependencies
        .get("minecraft")
        .cloned()
        .ok_or_else(|| PackError::Format("it doesn't say which Minecraft version it needs".into()))?;
    let loader = [("fabric-loader", "fabric"), ("quilt-loader", "quilt"), ("forge", "forge"), ("neoforge", "neoforge")]
        .iter()
        .find_map(|(key, kind)| index.dependencies.get(*key).map(|v| PackLoader { kind: kind.to_string(), version: v.clone() }));

    let mut files = Vec::new();
    let mut skipped = Vec::new();
    let mut foreign = Vec::new();
    for f in index.files {
        let Some(rel) = safe_rel(&f.path) else {
            return Err(PackError::Format(format!("it has an unsafe file path: {}", f.path)));
        };
        if f.env.as_ref().is_some_and(|e| e.client == "unsupported") {
            skipped.push(format!("{} (server only)", f.path));
            continue;
        }
        let urls: Vec<String> = f.downloads.into_iter().filter(|u| u.starts_with("https://")).collect();
        if urls.is_empty() {
            return Err(PackError::Format(format!("{} has no https download", f.path)));
        }
        for u in &urls {
            note_host(u, &mut foreign);
        }
        let sha1 = f.hashes.get("sha1").map(|h| h.to_ascii_lowercase());
        if sha1.is_none() {
            return Err(PackError::Format(format!("{} has no SHA-1 hash", f.path)));
        }
        files.push(PackFile { path: rel_key(&rel), urls, sha1, sha512: None, size: f.file_size, source: None });
    }
    let override_dirs = vec!["overrides".to_string(), "client-overrides".to_string()];
    Ok(PackInfo {
        format: PackFormat::Modrinth,
        name: index.name,
        version: index.version_id,
        summary: index.summary.unwrap_or_default(),
        author: String::new(),
        game_version,
        loader,
        files,
        manual: vec![],
        unresolved: vec![],
        skipped,
        foreign_hosts: foreign,
        override_count: names.count_under(&override_dirs),
        override_dirs,
        memory_mb: None,
        min_memory_mb: None,
        jvm_args: String::new(),
        notes: String::new(),
        icon: None,
        known: vec![],
    })
}

/// The `dependencies` entry for a loader.
pub(crate) fn loader_key(kind: &str) -> Option<&'static str> {
    match kind {
        "fabric" => Some("fabric-loader"),
        "quilt" => Some("quilt-loader"),
        "forge" => Some("forge"),
        "neoforge" => Some("neoforge"),
        _ => None,
    }
}
