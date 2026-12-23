//! CurseForge modpack zips: `manifest.json` lists project and file ids, plus
//! an overrides folder. The ids are looked up through the CurseForge API.

use crate::{PackError, PackFile, PackFormat, PackInfo, PackLoader, ManualFile, MissingFile, ZipOverrides};
use launcher_mods::Source;
use launcher_providers::Providers;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Manifest {
    pub minecraft: McSection,
    pub manifest_type: String,
    pub manifest_version: u32,
    pub name: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub author: String,
    pub files: Vec<ManifestFile>,
    #[serde(default = "default_overrides")]
    pub overrides: String,
}

fn default_overrides() -> String {
    "overrides".into()
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct McSection {
    pub version: String,
    #[serde(default)]
    pub mod_loaders: Vec<ModLoader>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recommended_ram: Option<u32>,
}

#[derive(Deserialize, Serialize)]
pub(crate) struct ModLoader {
    pub id: String,
    #[serde(default)]
    pub primary: bool,
}

#[derive(Deserialize, Serialize)]
pub(crate) struct ManifestFile {
    #[serde(rename = "projectID")]
    pub project_id: u64,
    #[serde(rename = "fileID")]
    pub file_id: u64,
    #[serde(default = "yes")]
    pub required: bool,
}

fn yes() -> bool {
    true
}

/// "forge-47.2.0" -> forge 47.2.0. NeoForge for 1.20.1 is published as
/// "neoforge-47.1.x" and newer ones as "neoforge-21.x"; both keep the version.
pub(crate) fn parse_loader(id: &str) -> Option<PackLoader> {
    let (kind, version) = id.split_once('-')?;
    let kind = kind.to_ascii_lowercase();
    matches!(kind.as_str(), "forge" | "fabric" | "quilt" | "neoforge").then(|| PackLoader { kind, version: version.to_string() })
}

/// Files looked up by id.
#[derive(Default)]
pub(crate) struct Resolved {
    pub files: Vec<PackFile>,
    pub manual: Vec<ManualFile>,
    pub skipped: Vec<String>,
}

pub(crate) async fn resolve(ids: &[u64], providers: &Providers) -> Result<Resolved, PackError> {
    let mut r = Resolved::default();
    let found = providers.curseforge.pack_files(ids).await?;
    for id in ids.iter().filter(|id| !found.iter().any(|f| f.version.id == id.to_string())) {
        r.skipped.push(format!("file {id} (no longer on CurseForge)"));
    }
    for info in found {
        let Some(kind) = info.kind else {
            r.skipped.push(format!("{} (not a mod, resource pack or shader)", if info.title.is_empty() { &info.version.name } else { &info.title }));
            continue;
        };
        let Some(file) = info.version.primary_file().cloned() else { continue };
        if launcher_mods::check_filename(&file.filename).is_err() {
            return Err(PackError::Format(format!("unsafe file name {}", file.filename)));
        }
        let path = format!("{}/{}", kind.folder(), file.filename);
        let source = Source {
            provider: launcher_providers::Provider::CurseForge,
            project_id: info.version.project_id.clone(),
            version_id: info.version.id.clone(),
            version_number: info.version.version_number.clone(),
            title: info.title.clone(),
            icon_url: info.icon_url.clone(),
            dependencies: info.version.dependencies.clone(),
        };
        match &file.url {
            Some(url) => r.files.push(PackFile { path, urls: vec![url.clone()], sha1: file.sha1.clone(), sha512: None, size: file.size, source: Some((kind, source)) }),
            None => r.manual.push(ManualFile {
                title: info.title,
                filename: file.filename.clone(),
                path,
                page_url: info.version.page_url.clone(),
                project_id: info.version.project_id,
                file_id: info.version.id,
            }),
        }
    }
    Ok(r)
}

/// Mod names by project id, from the pack's `modlist.html`.
fn mod_names(html: &str) -> HashMap<u64, String> {
    html.split("curseforge.com/projects/")
        .skip(1)
        .filter_map(|s| {
            let (id, rest) = s.split_once('"')?;
            let name = rest.split_once('>')?.1.split_once("</a>")?.0;
            let name = name.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'").replace("&amp;", "&");
            Some((id.parse().ok()?, name.trim().to_string()))
        })
        .collect()
}

pub(crate) async fn parse(bytes: &[u8], modlist: &str, names: ZipOverrides, providers: &Providers) -> Result<PackInfo, PackError> {
    let m: Manifest = serde_json::from_slice(bytes).map_err(|e| PackError::Format(format!("manifest.json: {e}")))?;
    if m.manifest_type != "minecraftModpack" {
        return Err(PackError::Format(format!("manifest type is {}, not a Minecraft modpack", m.manifest_type)));
    }
    let loader = m
        .minecraft
        .mod_loaders
        .iter()
        .find(|l| l.primary)
        .or(m.minecraft.mod_loaders.first())
        .and_then(|l| parse_loader(&l.id));
    let mut skipped: Vec<String> = m.files.iter().filter(|f| !f.required).map(|f| format!("project {} (optional)", f.project_id)).collect();
    let mut found = Resolved::default();
    let mut unresolved = Vec::new();
    if providers.curseforge.has_key() {
        let wanted: Vec<u64> = m.files.iter().filter(|f| f.required).map(|f| f.file_id).collect();
        found = resolve(&wanted, providers).await?;
        skipped.append(&mut found.skipped);
    } else {
        let names = mod_names(modlist);
        unresolved = m
            .files
            .iter()
            .filter(|f| f.required)
            .map(|f| MissingFile {
                project_id: f.project_id.to_string(),
                file_id: f.file_id.to_string(),
                title: names.get(&f.project_id).cloned().unwrap_or_else(|| format!("Project {}", f.project_id)),
                path: None,
                page_url: format!("https://www.curseforge.com/projects/{}", f.project_id),
            })
            .collect();
    }
    let override_dirs = vec![m.overrides.trim_matches('/').to_string()];
    Ok(PackInfo {
        format: PackFormat::CurseForge,
        name: m.name,
        version: m.version,
        summary: String::new(),
        author: m.author,
        game_version: m.minecraft.version,
        loader,
        files: found.files,
        manual: found.manual,
        unresolved,
        skipped,
        foreign_hosts: vec![],
        override_count: names.count_under(&override_dirs),
        override_dirs,
        memory_mb: m.minecraft.recommended_ram.filter(|r| *r > 0),
        min_memory_mb: None,
        jvm_args: String::new(),
        notes: String::new(),
        icon: None,
        known: vec![],
    })
}
