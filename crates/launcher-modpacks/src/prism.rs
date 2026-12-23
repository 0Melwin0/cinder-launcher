//! Prism Launcher and MultiMC instance exports: `mmc-pack.json` (versions),
//! `instance.cfg` (settings) and the whole game folder, all of it possibly
//! inside one top folder. Prism also notes where each mod came from in
//! `<folder>/.index/*.pw.toml`; those become our own records.

use crate::{rel_key, safe_rel, MissingFile, PackError, PackFile, PackFormat, PackInfo, PackLoader, ZipOverrides};
use launcher_mods::Source;
use launcher_providers::{ContentKind, Provider};
use serde::Deserialize;
use std::collections::{HashMap, HashSet};

pub(crate) struct Raw {
    /// "" or "<top folder>/".
    pub prefix: String,
    pub pack: Vec<u8>,
    pub cfg: String,
    /// (entry name, text) of every index file.
    pub index: Vec<(String, String)>,
}

/// Where the export starts in the archive, if this is one.
pub(crate) fn find(names: &[String]) -> Option<String> {
    names
        .iter()
        .filter_map(|n| n.strip_suffix("mmc-pack.json"))
        .filter(|p| p.is_empty() || (p.ends_with('/') && p.matches('/').count() == 1))
        .min_by_key(|p| p.len())
        .map(str::to_string)
}

/// Prism's own bookkeeping, not part of the game folder.
pub(crate) fn is_index(name: &str) -> bool {
    name.ends_with(".pw.toml") && name.contains("/.index/")
}

#[derive(Deserialize)]
struct MmcPack {
    components: Vec<Component>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Component {
    uid: String,
    #[serde(default)]
    version: Option<String>,
    #[serde(default)]
    cached_name: Option<String>,
    #[serde(default)]
    disabled: bool,
    #[serde(default)]
    dependency_only: bool,
}

#[derive(Deserialize)]
struct Index {
    filename: String,
    name: String,
    #[serde(default, rename = "x-prismlauncher-version-number")]
    version_number: Option<String>,
    #[serde(default)]
    download: Download,
    #[serde(default)]
    update: Update,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
struct Download {
    url: Option<String>,
    hash: String,
    hash_format: String,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Update {
    modrinth: Option<ModrinthRef>,
    curseforge: Option<CurseForgeRef>,
}

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case")]
struct ModrinthRef {
    mod_id: String,
    version: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case")]
struct CurseForgeRef {
    project_id: u64,
    file_id: u64,
}

/// `instance.cfg` is written by Qt: `key=value`, quoted when needed.
fn settings(cfg: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let mut general = true; // old files have no sections
    for line in cfg.lines() {
        let line = line.trim();
        if let Some(s) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            general = s == "General";
        } else if general && !line.starts_with(['#', ';']) {
            if let Some((k, v)) = line.split_once('=') {
                out.insert(k.trim().to_string(), unquote(v.trim()));
            }
        }
    }
    out
}

fn unquote(v: &str) -> String {
    let v = v.strip_prefix('"').and_then(|v| v.strip_suffix('"')).unwrap_or(v);
    let mut out = String::new();
    let mut it = v.chars().peekable();
    while let Some(c) = it.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match it.next() {
            Some('n') => out.push('\n'),
            Some('r') => {}
            Some('t') => out.push('\t'),
            Some('x') => {
                let mut code = 0u32;
                while let Some(d) = it.peek().and_then(|c| c.to_digit(16)).filter(|_| code <= 0xFFF) {
                    code = code * 16 + d;
                    it.next();
                }
                out.extend(char::from_u32(code));
            }
            Some(other) => out.push(other),
            None => {}
        }
    }
    out
}

fn kind_of_folder(folder: &str) -> Option<ContentKind> {
    launcher_mods::KINDS.into_iter().find(|k| k.folder() == folder)
}

pub(crate) fn parse(raw: Raw, names: ZipOverrides) -> Result<PackInfo, PackError> {
    let pack: MmcPack = serde_json::from_slice(&raw.pack).map_err(|e| PackError::Format(format!("mmc-pack.json: {e}")))?;
    let cfg = settings(&raw.cfg);
    let get = |k: &str| cfg.get(k).map(|v| v.trim()).filter(|v| !v.is_empty());
    let on = |k: &str| get(k) == Some("true");
    let number = |k: &str| get(k).and_then(|v| v.parse::<u32>().ok()).filter(|n| *n > 0);

    let mut game_version = None;
    let mut loader = None;
    let mut skipped = Vec::new();
    for c in pack.components.into_iter().filter(|c| !c.disabled) {
        let kind = match c.uid.as_str() {
            "net.minecraft" => {
                game_version = c.version;
                continue;
            }
            "net.fabricmc.fabric-loader" => "fabric",
            "org.quiltmc.quilt-loader" => "quilt",
            "net.minecraftforge" => "forge",
            "net.neoforged" => "neoforge",
            uid => {
                let part_of_game = c.dependency_only || uid.starts_with("org.lwjgl") || uid.contains("intermediary") || uid == "org.quiltmc.hashed";
                if !part_of_game {
                    skipped.push(format!("{} (extra Prism component)", c.cached_name.as_deref().unwrap_or(uid)));
                }
                continue;
            }
        };
        let version = c.version.ok_or_else(|| PackError::Format(format!("it doesn't say which {kind} version it needs")))?;
        loader = Some(PackLoader { kind: kind.into(), version });
    }
    let game_version = game_version.ok_or_else(|| PackError::Format("it doesn't say which Minecraft version it needs".into()))?;
    if on("OverrideCommands") {
        skipped.push("launch commands (they could run anything; add them again in the instance's settings)".into());
    }

    let game = ["minecraft", ".minecraft"]
        .iter()
        .map(|d| format!("{}{d}", raw.prefix))
        .find(|d| names.0.iter().any(|n| n.starts_with(&format!("{d}/"))))
        .unwrap_or_else(|| format!("{}minecraft", raw.prefix));
    let present: HashSet<&str> = names.0.iter().filter_map(|n| n.strip_prefix(&format!("{game}/"))).collect();

    let (mut files, mut known, mut unresolved, mut foreign) = (vec![], vec![], vec![], vec![]);
    for (entry, text) in &raw.index {
        let Some((folder, _)) = entry.strip_prefix(&format!("{game}/")).and_then(|e| e.split_once("/.index/")) else { continue };
        let Some(kind) = kind_of_folder(folder) else { continue };
        let ix: Index = match toml::from_str(text) {
            Ok(ix) => ix,
            Err(e) => {
                tracing::warn!(entry, error = %e, "unreadable Prism index file");
                continue;
            }
        };
        let filename = ix.filename.trim_end_matches(launcher_mods::DISABLED_SUFFIX).to_string();
        launcher_mods::check_filename(&filename).map_err(|_| PackError::Format(format!("unsafe file name {filename}")))?;
        let (provider, project_id, version_id) = match (&ix.update.modrinth, &ix.update.curseforge) {
            (Some(m), _) => (Provider::Modrinth, m.mod_id.clone(), m.version.clone()),
            (_, Some(c)) => (Provider::CurseForge, c.project_id.to_string(), c.file_id.to_string()),
            _ => continue,
        };
        let source = Source {
            provider,
            project_id: project_id.clone(),
            version_id: version_id.clone(),
            version_number: ix.version_number.unwrap_or_else(|| filename.clone()),
            title: ix.name.clone(),
            icon_url: None,
            dependencies: vec![],
        };
        let path = rel_key(&safe_rel(&format!("{folder}/{filename}")).ok_or_else(|| PackError::Format(format!("unsafe file name {filename}")))?);
        if present.contains(path.as_str()) || present.contains(format!("{path}{}", launcher_mods::DISABLED_SUFFIX).as_str()) {
            known.push((kind, filename, source));
            continue;
        }
        // Left out of the export: fetch it.
        match ix.download.url.filter(|u| u.starts_with("https://")) {
            Some(url) => {
                crate::mrpack::note_host(&url, &mut foreign);
                let hash = |f: &str| (ix.download.hash_format == f).then(|| ix.download.hash.to_ascii_lowercase());
                files.push(PackFile { path, urls: vec![url], sha1: hash("sha1"), sha512: hash("sha512"), size: 0, source: Some((kind, source)) });
            }
            None if provider == Provider::CurseForge => unresolved.push(MissingFile {
                page_url: format!("https://www.curseforge.com/projects/{project_id}"),
                project_id,
                file_id: version_id,
                title: ix.name,
                path: Some(path),
            }),
            None => skipped.push(format!("{} (no download address)", ix.name)),
        }
    }

    let icon = get("iconKey").map(|k| format!("{}{k}.png", raw.prefix)).filter(|n| names.0.contains(n));
    let override_dirs = vec![game];
    Ok(PackInfo {
        format: PackFormat::Prism,
        name: get("ExportName").or(get("name")).unwrap_or("Prism instance").to_string(),
        version: get("ExportVersion").filter(|_| get("ExportName").is_some()).unwrap_or_default().to_string(),
        summary: get("ExportSummary").unwrap_or_default().to_string(),
        author: get("ExportAuthor").unwrap_or_default().to_string(),
        game_version,
        loader,
        files,
        manual: vec![],
        unresolved,
        skipped,
        foreign_hosts: foreign,
        override_count: names.count_under(&override_dirs),
        override_dirs,
        memory_mb: number("MaxMemAlloc").filter(|_| on("OverrideMemory")),
        min_memory_mb: number("MinMemAlloc").filter(|_| on("OverrideMemory")),
        jvm_args: get("JvmArgs").filter(|_| on("OverrideJavaArgs")).unwrap_or_default().to_string(),
        notes: get("notes").unwrap_or_default().to_string(),
        icon,
        known,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qt_settings() {
        let s = settings("[General]\nname=\"Tim's \\x9b54 pack\"\nnotes=a\\nb\nJvmArgs=-Da=b -XX:+UseZGC\n[UI]\nname=no\n");
        assert_eq!((s["name"].as_str(), s["notes"].as_str(), s["JvmArgs"].as_str()), ("Tim's 魔 pack", "a\nb", "-Da=b -XX:+UseZGC"));
        assert_eq!(settings("name=Old MultiMC")["name"], "Old MultiMC");
    }

    #[test]
    fn finds_the_top() {
        let n = |v: &[&str]| find(&v.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(n(&["instance.cfg", "mmc-pack.json"]).as_deref(), Some(""));
        assert_eq!(n(&["My Pack/mmc-pack.json"]).as_deref(), Some("My Pack/"));
        assert_eq!(n(&["a/b/mmc-pack.json", "xmmc-pack.json"]), None);
    }
}
