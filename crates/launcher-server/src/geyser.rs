//! Geyser lets players on Bedrock Edition (consoles, phones, Windows) join a
//! Java server, and Floodgate lets them in without a Java account. Both are
//! server mods; this knows their files.

use crate::{write_atomic, ServerError};
use std::path::{Path, PathBuf};

/// Bedrock's own port.
pub const DEFAULT_PORT: u16 = 19132;

/// Modrinth projects, in the order to install them.
pub const PROJECTS: [&str; 2] = ["floodgate", "geyser"];

/// Geyser has a server mod for these loaders only.
pub fn supports(loader: &str) -> bool {
    matches!(loader, "fabric" | "neoforge")
}

/// Whether a mod file is Geyser or Floodgate.
pub fn is_part(filename: &str) -> bool {
    let n = filename.to_ascii_lowercase();
    PROJECTS.iter().any(|p| n.starts_with(p)) && (n.ends_with(".jar") || n.ends_with(".jar.disabled"))
}

/// Whether Geyser is there and turned on.
pub fn installed(game_dir: &Path) -> bool {
    std::fs::read_dir(game_dir.join("mods"))
        .into_iter()
        .flatten()
        .flatten()
        .any(|e| {
            let n = e.file_name().to_string_lossy().to_ascii_lowercase();
            n.starts_with("geyser") && n.ends_with(".jar")
        })
}

fn config(game_dir: &Path, loader: &str) -> PathBuf {
    let folder = if loader == "neoforge" { "Geyser-NeoForge" } else { "Geyser-Fabric" };
    game_dir.join("config").join(folder).join("config.yml")
}

fn read(path: &Path) -> Result<String, ServerError> {
    match std::fs::read_to_string(path) {
        Ok(t) => Ok(t),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(ServerError::io(path, e)),
    }
}

/// The port Bedrock players use.
pub fn port(game_dir: &Path, loader: &str) -> u16 {
    let text = read(&config(game_dir, loader)).unwrap_or_default();
    get(&text, "bedrock", "port").and_then(|p| p.parse().ok()).unwrap_or(DEFAULT_PORT)
}

/// Set what Cinder decides and leave the rest of the file alone. Geyser fills
/// in whatever is missing when it starts.
pub fn configure(game_dir: &Path, loader: &str, port: u16, name: &str) -> Result<(), ServerError> {
    let path = config(game_dir, loader);
    let mut text = read(&path)?;
    text = set(&text, "bedrock", "port", &port.to_string());
    text = set(&text, "java", "auth-type", "floodgate");
    // A JSON string is a valid YAML one, whatever is in the name.
    text = set(&text, "gameplay", "server-name", &serde_json::Value::from(name).to_string());
    let dir = path.parent().expect("has a folder");
    std::fs::create_dir_all(dir).map_err(|e| ServerError::io(dir, e))?;
    write_atomic(&path, text.as_bytes())
}

/// Lines of a top-level section, without its header.
fn section(lines: &[String], name: &str) -> Option<std::ops::Range<usize>> {
    let start = lines.iter().position(|l| l.trim_end() == format!("{name}:"))? + 1;
    let len = lines[start..].iter().take_while(|l| l.trim().is_empty() || l.starts_with([' ', '#'])).count();
    Some(start..start + len)
}

fn find(lines: &[String], name: &str, key: &str) -> Option<usize> {
    let prefix = format!("  {key}:");
    section(lines, name)?.find(|i| lines[*i].starts_with(&prefix))
}

fn get(text: &str, name: &str, key: &str) -> Option<String> {
    let lines: Vec<String> = text.lines().map(str::to_string).collect();
    let line = &lines[find(&lines, name, key)?];
    Some(line.split_once(':')?.1.split(" #").next()?.trim().trim_matches(['"', '\'']).to_string())
}

fn set(text: &str, name: &str, key: &str, value: &str) -> String {
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    let new = format!("  {key}: {value}");
    if let Some(i) = find(&lines, name, key) {
        lines[i] = new;
    } else if let Some(s) = section(&lines, name) {
        lines.insert(s.start, new);
    } else {
        lines.extend([format!("{name}:"), new]);
    }
    lines.join("\n") + "\n"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_a_short_file_and_edits_a_full_one() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(port(d.path(), "fabric"), DEFAULT_PORT);
        configure(d.path(), "fabric", 19140, "Tom's \"best\": #1").unwrap();
        let file = d.path().join("config/Geyser-Fabric/config.yml");
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            "bedrock:\n  port: 19140\njava:\n  auth-type: floodgate\ngameplay:\n  server-name: \"Tom's \\\"best\\\": #1\"\n"
        );
        let full = "# Geyser\n\n# Network\nbedrock:\n  # The IP\n  address: 0.0.0.0\n\n  # The port\n  port: 19132\n  webrtc-port: 0\n  signaling:\n    port: 5\njava:\n  auth-type: online\nadvanced:\n  java:\n    port: 1\n  bedrock:\n    port: 2\n";
        std::fs::write(&file, full).unwrap();
        configure(d.path(), "fabric", 19133, "x").unwrap();
        let want = full.replace("19132", "19133").replace("online", "floodgate") + "gameplay:\n  server-name: \"x\"\n";
        assert_eq!(std::fs::read_to_string(&file).unwrap(), want);
        assert_eq!((port(d.path(), "fabric"), port(d.path(), "neoforge")), (19133, DEFAULT_PORT));
    }

    #[test]
    fn finds_its_files() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("mods")).unwrap();
        std::fs::write(d.path().join("mods/Geyser-Fabric-2.13.0.jar.disabled"), "").unwrap();
        assert!(!installed(d.path()), "a mod that is off does nothing");
        std::fs::write(d.path().join("mods/Geyser-Fabric-2.13.0.jar"), "").unwrap();
        assert!(installed(d.path()));
        assert!(is_part("Floodgate-Fabric-2.2.8-b72.jar") && is_part("geyser-neoforge.jar.disabled"));
        assert!(!is_part("fabric-api.jar") && !is_part("geyser.txt"));
    }
}
