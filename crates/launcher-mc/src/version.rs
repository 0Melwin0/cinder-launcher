//! Version JSON (`versions/<id>/<id>.json`) and library resolution.

use crate::maven::MavenCoord;
use crate::rules::{rules_allow, Environment, Rule};
use serde::Deserialize;
use std::collections::HashMap;

pub const LIBRARIES_BASE: &str = "https://libraries.minecraft.net/";

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VersionJson {
    pub id: String,
    #[serde(rename = "type", default)]
    pub kind: Option<String>,
    pub main_class: Option<String>,
    #[serde(default)]
    pub inherits_from: Option<String>,
    /// Pre-1.13 argument string.
    #[serde(default)]
    pub minecraft_arguments: Option<String>,
    /// 1.13+ structured arguments.
    #[serde(default)]
    pub arguments: Option<Arguments>,
    #[serde(default)]
    pub asset_index: Option<AssetIndexRef>,
    #[serde(default)]
    pub assets: Option<String>,
    #[serde(default)]
    pub downloads: HashMap<String, Download>,
    #[serde(default)]
    pub libraries: Vec<Library>,
    #[serde(default)]
    pub java_version: Option<JavaVersion>,
    #[serde(default)]
    pub logging: Option<Logging>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct Arguments {
    #[serde(default)]
    pub game: Vec<Argument>,
    #[serde(default)]
    pub jvm: Vec<Argument>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
pub enum Argument {
    Plain(String),
    Conditional { rules: Vec<Rule>, value: StringOrList },
}

#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
pub enum StringOrList {
    One(String),
    Many(Vec<String>),
}

impl Argument {
    /// Raw (un-substituted) values that apply in `env`.
    pub fn values(&self, env: &Environment) -> Vec<&str> {
        match self {
            Argument::Plain(s) => vec![s.as_str()],
            Argument::Conditional { rules, value } if rules_allow(Some(rules), env) => match value {
                StringOrList::One(s) => vec![s.as_str()],
                StringOrList::Many(v) => v.iter().map(String::as_str).collect(),
            },
            Argument::Conditional { .. } => vec![],
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetIndexRef {
    pub id: String,
    pub sha1: String,
    pub size: u64,
    #[serde(default)]
    pub total_size: Option<u64>,
    pub url: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Download {
    pub sha1: String,
    pub size: u64,
    pub url: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JavaVersion {
    pub component: String,
    pub major_version: u32,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Logging {
    pub client: Option<LoggingConfig>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct LoggingConfig {
    pub argument: String,
    pub file: LoggingFile,
    #[serde(rename = "type")]
    pub kind: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct LoggingFile {
    pub id: String,
    pub sha1: String,
    pub size: u64,
    pub url: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Library {
    pub name: String,
    #[serde(default)]
    pub downloads: Option<LibraryDownloads>,
    /// Maven repository base for loader-style entries without `downloads`.
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub sha1: Option<String>,
    #[serde(default)]
    pub size: Option<u64>,
    #[serde(default)]
    pub rules: Option<Vec<Rule>>,
    /// Legacy natives: OS name -> classifier template (`natives-windows-${arch}`).
    #[serde(default)]
    pub natives: Option<HashMap<String, String>>,
    #[serde(default)]
    pub extract: Option<Extract>,
    /// Old Forge profiles: `false` marks server-only libraries.
    #[serde(default)]
    pub clientreq: Option<bool>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct LibraryDownloads {
    #[serde(default)]
    pub artifact: Option<Artifact>,
    #[serde(default)]
    pub classifiers: Option<HashMap<String, Artifact>>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Artifact {
    #[serde(default)]
    pub path: Option<String>,
    pub sha1: Option<String>,
    pub size: Option<u64>,
    pub url: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct Extract {
    #[serde(default)]
    pub exclude: Vec<String>,
}

/// A library file to fetch, after rules and natives selection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedLibrary {
    pub coord: MavenCoord,
    /// Relative path inside the shared `libraries/` dir, `/`-separated.
    pub path: String,
    pub url: Option<String>,
    pub sha1: Option<String>,
    pub size: Option<u64>,
    /// Native library jar whose contents are extracted at launch.
    pub native: bool,
    pub extract_exclude: Vec<String>,
}

impl VersionJson {
    pub fn client_download(&self) -> Option<&Download> {
        self.downloads.get("client")
    }

    /// Apply this (loader) profile on top of the `parent` it inherits from,
    /// the way the official launcher does:
    /// - main class, legacy argument string, Java version and logging come from
    ///   the child when it has them, otherwise from the parent;
    /// - structured arguments are the parent's followed by the child's;
    /// - libraries are the child's followed by the parent's, and a parent
    ///   library is dropped when the child lists the same
    ///   `group:artifact[:classifier]` (the loader's version wins).
    pub fn merge_onto(self, parent: VersionJson) -> VersionJson {
        let child_keys: std::collections::HashSet<String> = self
            .libraries
            .iter()
            .filter_map(|l| MavenCoord::parse(&l.name).map(|c| c.key()))
            .collect();
        let mut libraries = self.libraries;
        libraries.extend(
            parent
                .libraries
                .into_iter()
                .filter(|l| MavenCoord::parse(&l.name).is_none_or(|c| !child_keys.contains(&c.key()))),
        );
        let arguments = match (parent.arguments, self.arguments) {
            (None, None) => None,
            (p, c) => {
                let (p, c) = (p.unwrap_or_default(), c.unwrap_or_default());
                Some(Arguments {
                    game: p.game.into_iter().chain(c.game).collect(),
                    jvm: p.jvm.into_iter().chain(c.jvm).collect(),
                })
            }
        };
        let mut downloads = parent.downloads;
        downloads.extend(self.downloads);
        VersionJson {
            id: self.id,
            kind: self.kind.or(parent.kind),
            main_class: self.main_class.or(parent.main_class),
            inherits_from: None,
            minecraft_arguments: self.minecraft_arguments.or(parent.minecraft_arguments),
            arguments,
            asset_index: self.asset_index.or(parent.asset_index),
            assets: self.assets.or(parent.assets),
            downloads,
            libraries,
            java_version: self.java_version.or(parent.java_version),
            logging: self.logging.or(parent.logging),
        }
    }

    /// Libraries applicable to `env`. Later entries with the same
    /// `group:artifact[:classifier]` replace earlier ones (loader overrides).
    pub fn resolve_libraries(&self, env: &Environment) -> Vec<ResolvedLibrary> {
        let mut out: Vec<ResolvedLibrary> = Vec::new();
        let mut index: HashMap<String, usize> = HashMap::new();
        for resolved in self.all_libraries(env) {
            let key = resolved.coord.key();
            match index.get(&key) {
                Some(&i) => out[i] = resolved,
                None => {
                    index.insert(key, out.len());
                    out.push(resolved);
                }
            }
        }
        out
    }

    /// The same, but every version of each library. Installer tools each have
    /// their own classpath and may need different versions of one library.
    pub fn all_libraries(&self, env: &Environment) -> Vec<ResolvedLibrary> {
        self.libraries
            .iter()
            .filter(|lib| rules_allow(lib.rules.as_deref(), env) && lib.clientreq != Some(false))
            .flat_map(|lib| resolve_one(lib, env))
            .collect()
    }
}

fn resolve_one(lib: &Library, env: &Environment) -> Vec<ResolvedLibrary> {
    let Some(coord) = MavenCoord::parse(&lib.name) else {
        tracing::warn!(name = %lib.name, "skipping library with invalid maven name");
        return vec![];
    };
    let mut out = Vec::new();
    let excludes = lib.extract.clone().unwrap_or_default().exclude;

    // Main artifact.
    let modern_native = coord
        .classifier
        .as_deref()
        .is_some_and(|c| c.starts_with("natives-"));
    if let Some(art) = lib.downloads.as_ref().and_then(|d| d.artifact.as_ref()) {
        out.push(ResolvedLibrary {
            path: art.path.clone().unwrap_or_else(|| coord.path()),
            coord: coord.clone(),
            url: non_empty(&art.url),
            sha1: art.sha1.clone(),
            size: art.size,
            native: modern_native,
            extract_exclude: excludes.clone(),
        });
    } else if lib.natives.is_none() {
        // Loader-style entry: maven base URL + coordinate path.
        // (Legacy natives-only entries have no main artifact.)
        let base = lib.url.clone().unwrap_or_else(|| LIBRARIES_BASE.to_string());
        let base = if base.ends_with('/') { base } else { format!("{base}/") };
        out.push(ResolvedLibrary {
            path: coord.path(),
            url: Some(format!("{base}{}", coord.path())),
            coord: coord.clone(),
            sha1: lib.sha1.clone(),
            size: lib.size,
            native: modern_native,
            extract_exclude: excludes.clone(),
        });
    }

    // Legacy natives classifier.
    if let Some(template) = lib.natives.as_ref().and_then(|n| n.get(&env.os_name)) {
        let classifier = template.replace("${arch}", env.arch_bits());
        let art = lib
            .downloads
            .as_ref()
            .and_then(|d| d.classifiers.as_ref())
            .and_then(|c| c.get(&classifier));
        let native_coord = MavenCoord { classifier: Some(classifier), ..coord.clone() };
        match art {
            Some(art) => out.push(ResolvedLibrary {
                path: art.path.clone().unwrap_or_else(|| native_coord.path()),
                coord: native_coord,
                url: non_empty(&art.url),
                sha1: art.sha1.clone(),
                size: art.size,
                native: true,
                extract_exclude: excludes,
            }),
            None => {
                let base = lib.url.clone().unwrap_or_else(|| LIBRARIES_BASE.to_string());
                let base = if base.ends_with('/') { base } else { format!("{base}/") };
                out.push(ResolvedLibrary {
                    path: native_coord.path(),
                    url: Some(format!("{base}{}", native_coord.path())),
                    coord: native_coord,
                    sha1: None,
                    size: None,
                    native: true,
                    extract_exclude: excludes,
                })
            }
        }
    }
    out
}

fn non_empty(s: &str) -> Option<String> {
    (!s.is_empty()).then(|| s.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &str = include_str!("../tests/fixtures/version_sample.json");

    fn env(os: &str, arch: &str) -> Environment {
        Environment {
            os_name: os.into(),
            os_version: String::new(),
            arch: arch.into(),
            features: HashMap::new(),
        }
    }

    #[test]
    fn parses_fixture() {
        let v: VersionJson = serde_json::from_str(FIXTURE).unwrap();
        assert_eq!(v.id, "sample");
        assert_eq!(v.main_class.as_deref(), Some("net.minecraft.client.main.Main"));
        assert_eq!(v.java_version.as_ref().unwrap().major_version, 21);
        assert!(v.client_download().is_some());
    }

    #[test]
    fn resolves_per_platform() {
        let v: VersionJson = serde_json::from_str(FIXTURE).unwrap();
        let win: Vec<_> = v.resolve_libraries(&env("windows", "x86_64"));
        let names: Vec<_> = win.iter().map(|l| l.coord.key()).collect();
        assert!(names.contains(&"com.mojang:brigadier".to_string()));
        assert!(names.contains(&"org.lwjgl:lwjgl:natives-windows".to_string()));
        assert!(!names.contains(&"org.lwjgl:lwjgl:natives-macos".to_string()));
        // Legacy natives selected via classifier map.
        let legacy = win.iter().find(|l| l.coord.key() == "org.lwjgl.lwjgl:lwjgl-platform:natives-windows").unwrap();
        assert!(legacy.native);
        assert_eq!(legacy.extract_exclude, vec!["META-INF/".to_string()]);
        // Loader-style library with a maven base URL.
        let fabric = win.iter().find(|l| l.coord.artifact == "fabric-loader").unwrap();
        assert_eq!(
            fabric.url.as_deref(),
            Some("https://maven.fabricmc.net/net/fabricmc/fabric-loader/0.16.9/fabric-loader-0.16.9.jar")
        );

        let mac = v.resolve_libraries(&env("osx", "arm64"));
        let names: Vec<_> = mac.iter().map(|l| l.coord.key()).collect();
        assert!(names.contains(&"org.lwjgl:lwjgl:natives-macos-arm64".to_string()));
        assert!(!names.iter().any(|n| n.contains("natives-windows")));
    }

    #[test]
    fn merges_loader_profile() {
        let parent: VersionJson = serde_json::from_str(FIXTURE).unwrap();
        let child: VersionJson = serde_json::from_str(
            r#"{"id":"loader-1","inheritsFrom":"sample","mainClass":"loader.Main",
                "arguments":{"game":["--loader"],"jvm":["-Dloader=1"]},
                "libraries":[{"name":"com.mojang:brigadier:9.9.9","url":"https://maven.example/"},
                             {"name":"a.b:server-only:1","clientreq":false}]}"#,
        )
        .unwrap();
        let parent_libs = parent.libraries.len();
        let parent_game = parent.arguments.as_ref().unwrap().game.len();
        let m = child.merge_onto(parent);
        assert_eq!(m.id, "loader-1");
        assert_eq!(m.main_class.as_deref(), Some("loader.Main"));
        assert!(m.inherits_from.is_none());
        assert!(m.asset_index.is_some() && m.client_download().is_some());
        assert_eq!(m.java_version.as_ref().unwrap().major_version, 21);
        // The loader's brigadier replaces vanilla's, and comes first.
        assert_eq!(m.libraries.len(), parent_libs + 1);
        assert_eq!(m.libraries[0].name, "com.mojang:brigadier:9.9.9");
        assert_eq!(m.libraries.iter().filter(|l| l.name.starts_with("com.mojang:brigadier:")).count(), 1);
        let args = m.arguments.as_ref().unwrap();
        assert_eq!(args.game.len(), parent_game + 1);
        assert!(matches!(args.game.last(), Some(Argument::Plain(s)) if s == "--loader"));
        let libs = m.resolve_libraries(&env("windows", "x86_64"));
        assert!(!libs.iter().any(|l| l.coord.artifact == "server-only"));
    }

    #[test]
    fn conditional_arguments() {
        let v: VersionJson = serde_json::from_str(FIXTURE).unwrap();
        let args = v.arguments.unwrap();
        let mut e = env("windows", "x86_64");
        let game: Vec<&str> = args.game.iter().flat_map(|a| a.values(&e)).collect();
        assert!(!game.contains(&"--demo"));
        e.features.insert("is_demo_user".into(), true);
        let game: Vec<&str> = args.game.iter().flat_map(|a| a.values(&e)).collect();
        assert!(game.contains(&"--demo"));
    }
}
