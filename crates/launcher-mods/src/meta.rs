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
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub authors: String,
    #[serde(default)]
    pub homepage: Option<String>,
    /// Path of its picture inside the jar.
    #[serde(default)]
    pub icon: Option<String>,
    /// Declares that it only runs on the client.
    #[serde(default)]
    pub client_only: bool,
    /// Mods it already contains under their own id, or never runs with
    /// (Fabric's `provides` and `breaks`).
    #[serde(default)]
    pub excludes: Vec<String>,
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
            description: str_of(&ql["metadata"]["description"]),
            authors: names(&ql["metadata"]["contributors"]),
            homepage: link(ql["metadata"]["contact"]["homepage"].as_str()),
            icon: icon_path(&ql["metadata"]["icon"]),
            client_only: j["minecraft"]["environment"] == "client",
            loaders: vec![],
            excludes: vec![],
        });
    }
    if let Some(j) = read("fabric.mod.json").and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok()) {
        loaders.push("fabric".to_string());
        meta.get_or_insert(JarMeta {
            mod_id: str_of(&j["id"]),
            name: str_of(&j["name"]),
            version: str_of(&j["version"]),
            description: str_of(&j["description"]),
            authors: names(&j["authors"]),
            homepage: link(j["contact"]["homepage"].as_str()),
            icon: icon_path(&j["icon"]),
            client_only: j["environment"] == "client",
            loaders: vec![],
            excludes: excludes(&j),
        });
    }
    let manifest_version = read("META-INF/MANIFEST.MF").and_then(|m| {
        m.lines().find_map(|l| l.strip_prefix("Implementation-Version:").map(|v| v.trim().to_string()))
    });
    for (file, loader) in [("META-INF/neoforge.mods.toml", "neoforge"), ("META-INF/mods.toml", "forge")] {
        if let Some(t) = read(file) {
            loaders.push(loader.to_string());
            if meta.is_none() {
                let mut m = toml_mod(&t).unwrap_or_else(|| first_toml_mod(&t));
                if m.version.contains("${") {
                    m.version = manifest_version.clone().unwrap_or_default();
                }
                meta = Some(m);
            }
        }
    }
    let wraps_mods = read("META-INF/jarjar/metadata.json").is_some();
    if let Some(s) = read("mcmod.info") {
        // Newer jars that only wrap others keep this file for the name alone;
        // the loader is a matter of the jars inside.
        if !wraps_mods {
            loaders.push("forge".to_string());
        }
        if meta.is_none() {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&s) {
                let first = if v.is_array() { v[0].clone() } else { v["modList"][0].clone() };
                meta = Some(JarMeta {
                    mod_id: str_of(&first["modid"]),
                    name: str_of(&first["name"]),
                    version: str_of(&first["version"]),
                    description: str_of(&first["description"]),
                    authors: names(if first["authorList"].is_array() { &first["authorList"] } else { &first["authors"] }),
                    homepage: link(first["url"].as_str()),
                    icon: icon_path(&first["logoFile"]),
                    client_only: first["clientSideOnly"] == true,
                    loaders: vec![],
                    excludes: vec![],
                });
            }
        }
    }
    loaders.dedup();
    meta.map(|mut m| {
        if m.name.is_empty() {
            m.name = m.mod_id.clone();
        }
        m.loaders = loaders;
        m.description = tidy(&m.description);
        m
    })
}

fn str_of(v: &serde_json::Value) -> String {
    v.as_str().unwrap_or_default().to_string()
}

/// From a `fabric.mod.json`. Mods it only breaks with in some versions are
/// left to the version check at install.
fn excludes(j: &serde_json::Value) -> Vec<String> {
    let provides = j["provides"].as_array().into_iter().flatten().filter_map(|v| v.as_str());
    let breaks = j["breaks"].as_object().into_iter().flatten().filter(|(_, v)| *v == "*").map(|(id, _)| id.as_str());
    provides.chain(breaks).map(str::to_string).collect()
}

/// People in Fabric's list (names, or objects with a name) or Quilt's map.
fn names(v: &serde_json::Value) -> String {
    let list: Vec<String> = match v {
        serde_json::Value::Array(a) => a.iter().map(|p| p.as_str().or(p["name"].as_str()).unwrap_or_default().to_string()).collect(),
        serde_json::Value::Object(o) => o.keys().cloned().collect(),
        serde_json::Value::String(s) => vec![s.clone()],
        _ => vec![],
    };
    list.into_iter().filter(|n| !n.is_empty()).collect::<Vec<_>>().join(", ")
}

fn link(url: Option<&str>) -> Option<String> {
    url.map(str::trim).filter(|u| u.starts_with("https://") || u.starts_with("http://")).map(str::to_string)
}

/// A path, or the largest of `{"64": "a.png", "128": "b.png"}`.
fn icon_path(v: &serde_json::Value) -> Option<String> {
    let p = match v {
        serde_json::Value::Object(o) => o.iter().max_by_key(|(k, _)| k.parse::<u32>().unwrap_or(0))?.1.as_str()?,
        v => v.as_str()?,
    };
    (!p.trim().is_empty()).then(|| p.trim().trim_start_matches("./").trim_start_matches('/').to_string())
}

/// Trim every line, keep single blank lines, cap the length, and drop
/// Minecraft's `§x` colour codes.
fn tidy(text: &str) -> String {
    let mut plain = String::new();
    let mut it = text.chars();
    while let Some(c) = it.next() {
        if c == '§' {
            it.next();
        } else {
            plain.push(c);
        }
    }
    let mut out = String::new();
    for line in plain.lines().map(str::trim) {
        if !(line.is_empty() && (out.is_empty() || out.ends_with("\n\n"))) {
            out.push_str(line);
            out.push('\n');
        }
    }
    out.trim_end().chars().take(4000).collect()
}

/// The picture in a mod or pack file: the one it names, else the usual names.
pub fn read_icon(path: &Path, named: Option<&str>) -> Option<Vec<u8>> {
    const MAX: u64 = 4 * 1024 * 1024;
    let mut zip = zip::ZipArchive::new(std::fs::File::open(path).ok()?).ok()?;
    let mut tries: Vec<String> = named.map(str::to_string).into_iter().collect();
    tries.extend(["pack.png", "icon.png", "logo.png"].map(String::from));
    // Else the only picture at the top of the jar.
    let top: Vec<String> = zip.file_names().filter(|n| !n.contains('/') && n.to_ascii_lowercase().ends_with(".png")).map(str::to_string).collect();
    if let [one] = top.as_slice() {
        tries.push(one.clone());
    }
    for name in tries {
        let Ok(e) = zip.by_name(&name) else { continue };
        if e.size() > MAX {
            continue;
        }
        let mut buf = Vec::new();
        if e.take(MAX).read_to_end(&mut buf).is_ok() && image_type(&buf).is_some() {
            return Some(buf);
        }
    }
    None
}

pub fn image_type(b: &[u8]) -> Option<&'static str> {
    if b.starts_with(b"\x89PNG") {
        Some("image/png")
    } else if b.starts_with(b"\xff\xd8\xff") {
        Some("image/jpeg")
    } else if b.starts_with(b"GIF8") {
        Some("image/gif")
    } else if b.len() > 12 && &b[..4] == b"RIFF" && &b[8..12] == b"WEBP" {
        Some("image/webp")
    } else {
        None
    }
}

/// The first mod in a `mods.toml`. Some keys may stand at the top instead.
fn toml_mod(text: &str) -> Option<JarMeta> {
    let t: toml::Table = text.trim_start_matches('\u{feff}').parse().ok()?;
    let first = t.get("mods")?.as_array()?.first()?.as_table()?;
    let get = |k: &str| first.get(k).or_else(|| t.get(k));
    let text = |k: &str| get(k).and_then(|v| v.as_str()).unwrap_or_default().trim().to_string();
    let authors = match get("authors") {
        Some(toml::Value::Array(a)) => a.iter().filter_map(|v| v.as_str()).collect::<Vec<_>>().join(", "),
        _ => text("authors"),
    };
    Some(JarMeta {
        mod_id: text("modId"),
        name: text("displayName"),
        version: text("version"),
        loaders: vec![],
        excludes: vec![],
        description: text("description"),
        authors,
        homepage: link(get("displayURL").and_then(|v| v.as_str())),
        icon: Some(text("logoFile")).filter(|l| !l.is_empty()),
        client_only: toml_client_only(&t, &text("modId")),
    })
}

/// Forge's own flag, or needing the game or loader on the client side only.
fn toml_client_only(t: &toml::Table, id: &str) -> bool {
    if t.get("clientSideOnly").and_then(|v| v.as_bool()) == Some(true) {
        return true;
    }
    let deps = t.get("dependencies").and_then(|d| d.get(id)).and_then(|d| d.as_array());
    deps.into_iter().flatten().any(|d| {
        let get = |k: &str| d.get(k).and_then(|v| v.as_str()).unwrap_or_default();
        matches!(get("modId"), "minecraft" | "forge" | "neoforge") && get("side").eq_ignore_ascii_case("client")
    })
}

/// For files that aren't valid TOML: the first `[[mods]]` table's modId/displayName/version, without a full
/// TOML parser (line by line).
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

    #[test]
    fn unlisted_mod_describes_itself() {
        let toml = "license=\"x\"\n[[mods]] #mandatory\nmodId=\"physicsmod\" #m\nversion=\"3.0.37\"\ndisplayName=\"Physics Mod\"\ndisplayURL=\"https://example.com/\" #o\nlogoFile=\"icon.png\"\nauthors=\"Someone\"\ndescription='''\n\u{a7}aSmash\n  things!\n'''\n[[mixins]]\nconfig=\"a\"\n";
        let dir = tempfile::tempdir().unwrap();
        let jar = dir.path().join("p.jar");
        let mut z = zip::ZipWriter::new(std::fs::File::create(&jar).unwrap());
        let o = zip::write::SimpleFileOptions::default();
        for (n, b) in [("META-INF/neoforge.mods.toml", toml.as_bytes()), ("icon.png", b"\x89PNG fake"), ("other.png", b"\x89PNG no")] {
            z.start_file(n, o).unwrap();
            std::io::Write::write_all(&mut z, b).unwrap();
        }
        z.finish().unwrap();
        let m = read_jar_meta(&jar).unwrap();
        assert_eq!((m.name.as_str(), m.version.as_str(), m.authors.as_str(), m.description.as_str()), ("Physics Mod", "3.0.37", "Someone", "Smash\nthings!"));
        assert_eq!((m.homepage.as_deref(), m.icon.as_deref()), (Some("https://example.com/"), Some("icon.png")));
        assert_eq!(read_icon(&jar, m.icon.as_deref()).unwrap(), b"\x89PNG fake");
        // A named picture that isn't there falls back.
        assert_eq!(read_icon(&jar, Some("gone.png")).unwrap(), b"\x89PNG fake");
    }

    #[test]
    fn wrapper_jar_claims_no_loader() {
        let dir = tempfile::tempdir().unwrap();
        let read = |name: &str, wrapped: bool| {
            let jar = dir.path().join(name);
            let mut z = zip::ZipWriter::new(std::fs::File::create(&jar).unwrap());
            let o = zip::write::SimpleFileOptions::default();
            z.start_file("mcmod.info", o).unwrap();
            std::io::Write::write_all(&mut z, br#"[{"modid":"m","name":"M","version":"1","authorList":["A"]}]"#).unwrap();
            if wrapped {
                z.start_file("META-INF/jarjar/metadata.json", o).unwrap();
                std::io::Write::write_all(&mut z, b"{}").unwrap();
            }
            z.finish().unwrap();
            read_jar_meta(&jar).unwrap()
        };
        assert_eq!((read("w.jar", true).loaders.len(), read("w.jar", true).authors.as_str()), (0, "A"));
        assert_eq!(read("old.jar", false).loaders, ["forge"]);
    }

    #[test]
    fn knows_client_only_mods() {
        let m = |t: &str| toml_mod(t).unwrap().client_only;
        let dep = |id: &str, side: &str| format!("[[mods]]\nmodId=\"a\"\n[[dependencies.a]]\nmodId=\"{id}\"\nside=\"{side}\"\n");
        assert!(m("clientSideOnly=true\n[[mods]]\nmodId=\"a\"\n") && m(&dep("minecraft", "CLIENT")));
        assert!(!m(&dep("minecraft", "BOTH")) && !m(&dep("othermod", "CLIENT")));
    }

    #[test]
    fn json_people_and_icons() {
        let v = serde_json::json!({ "a": ["X", { "name": "Y" }], "i": { "16": "s.png", "128": "/b.png" } });
        assert_eq!((names(&v["a"]).as_str(), icon_path(&v["i"]).as_deref()), ("X, Y", Some("b.png")));
        assert_eq!(link(Some("javascript:alert(1)")), None);
    }
}
