//! CurseForge modpack zips: `manifest.json` lists project and file ids, plus
//! an overrides folder. The ids are looked up through the CurseForge API.

use crate::{PackError, PackFile, PackFormat, PackInfo, PackLoader, ManualFile, ZipOverrides};
use launcher_mods::Source;
use launcher_providers::Providers;
use serde::{Deserialize, Serialize};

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

pub(crate) async fn parse(bytes: &[u8], names: ZipOverrides, providers: &Providers) -> Result<PackInfo, PackError> {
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
    if !providers.curseforge.has_key() {
        return Err(PackError::Invalid(
            "CurseForge modpacks list their mods by id, and looking those up needs a CurseForge API key (Settings → Accounts & services).".into(),
        ));
    }
    let wanted: Vec<u64> = m.files.iter().filter(|f| f.required).map(|f| f.file_id).collect();
    let resolved = providers.curseforge.pack_files(&wanted).await?;

    let mut files = Vec::new();
    let mut manual = Vec::new();
    let mut skipped: Vec<String> = m.files.iter().filter(|f| !f.required).map(|f| format!("project {} (optional)", f.project_id)).collect();
    for info in resolved {
        let Some(kind) = info.kind else {
            skipped.push(format!("{} (not a mod, resource pack or shader)", if info.title.is_empty() { &info.version.name } else { &info.title }));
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
            icon_url: None,
            dependencies: info.version.dependencies.clone(),
        };
        match &file.url {
            Some(url) => files.push(PackFile { path, urls: vec![url.clone()], sha1: file.sha1.clone(), size: file.size, source: Some((kind, source)) }),
            None => manual.push(ManualFile { title: info.title, filename: file.filename.clone(), path, page_url: info.version.page_url.clone() }),
        }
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
        files,
        manual,
        skipped,
        foreign_hosts: vec![],
        override_count: names.count_under(&override_dirs),
        override_dirs,
    })
}
