//! What a mod jar says about itself: Fabric (`fabric.mod.json`), Quilt
//! (`quilt.mod.json`), Forge/NeoForge (`META-INF/mods.toml`,
//! `META-INF/neoforge.mods.toml`) and old Forge (`mcmod.info`).

use serde::{Deserialize, Serialize};
use std::io::Read;
use std::path::Path;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct JarMeta {
    pub mod_id: String,
    pub name: String,
    pub version: String,
    /// Loaders this jar declares itself for.
    pub loaders: Vec<String>,
}

pub fn read_jar_meta(path: &Path) -> Option<JarMeta> {
    let file = std::fs::File::open(path).ok()?;
    let mut zip = zip::ZipArchive::new(file).ok()?;
    let mut read = |name: &str| -> Option<String> {
        let mut e = zip.by_name(name).ok()?;
        let mut s = String::new();
        e.read_to_string(&mut s).ok()?;
        Some(s)
    };
    let mut loaders = Vec::new();
    let mut meta: Option<JarMeta> = None;

    if let Some(j) = read("quilt.mod.json").and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok()) {
        let ql = &j["quilt_loader"];
        loaders.push("quilt".to_string());
        meta = Some(JarMeta {
            mod_id: str_of(&ql["id"]),
            name: str_of(&ql["metadata"]["name"]),
            version: str_of(&ql["version"]),
            loaders: vec![],
        });
    }
    if let Some(j) = read("fabric.mod.json").and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok()) {
        loaders.push("fabric".to_string());
        meta.get_or_insert(JarMeta { mod_id: str_of(&j["id"]), name: str_of(&j["name"]), version: str_of(&j["version"]), loaders: vec![] });
    }
    let manifest_version = read("META-INF/MANIFEST.MF").and_then(|m| {
        m.lines().find_map(|l| l.strip_prefix("Implementation-Version:").map(|v| v.trim().to_string()))
    });
    for (file, loader) in [("META-INF/neoforge.mods.toml", "neoforge"), ("META-INF/mods.toml", "forge")] {
        if let Some(t) = read(file) {
            loaders.push(loader.to_string());
            if meta.is_none() {
                let mut m = first_toml_mod(&t);
                if m.version.contains("${") {
                    m.version = manifest_version.clone().unwrap_or_default();
                }
                meta = Some(m);
            }
        }
    }
    if let Some(s) = read("mcmod.info") {
        loaders.push("forge".to_string());
        if meta.is_none() {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&s) {
                let first = if v.is_array() { v[0].clone() } else { v["modList"][0].clone() };
                meta = Some(JarMeta { mod_id: str_of(&first["modid"]), name: str_of(&first["name"]), version: str_of(&first["version"]), loaders: vec![] });
            }
        }
    }
    loaders.dedup();
    meta.map(|mut m| {
        if m.name.is_empty() {
            m.name = m.mod_id.clone();
        }
        m.loaders = loaders;
        m
    })
}

fn str_of(v: &serde_json::Value) -> String {
    v.as_str().unwrap_or_default().to_string()
}

/// The first `[[mods]]` table's modId/displayName/version, without a full
/// TOML parser (these files are simple and only three keys are needed).
fn first_toml_mod(toml: &str) -> JarMeta {
    let mut m = JarMeta::default();
    let mut in_mods = false;
    for line in toml.lines() {
        let line = line.trim();
        if line.starts_with("[[") || line.starts_with('[') {
            if in_mods && !line.starts_with("[[mods]]") {
                break;
            }
            if line.starts_with("[[mods]]") {
                if in_mods {
                    break;
                }
                in_mods = true;
            }
            continue;
        }
        if !in_mods {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else { continue };
        let v = v.split('#').next().unwrap_or("").trim().trim_matches(|c| c == '"' || c == '\'').to_string();
        match k.trim() {
            "modId" => m.mod_id = v,
            "displayName" => m.name = v,
            "version" => m.version = v,
            _ => {}
        }
    }
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toml_first_mod() {
        let t = "modLoader=\"javafml\"\n[[mods]]\nmodId=\"jei\" # id\ndisplayName='Just Enough Items'\nversion=\"${file.jarVersion}\"\n[[dependencies.jei]]\nmodId=\"forge\"\n";
        let m = first_toml_mod(t);
        assert_eq!((m.mod_id.as_str(), m.name.as_str(), m.version.as_str()), ("jei", "Just Enough Items", "${file.jarVersion}"));
    }
}
