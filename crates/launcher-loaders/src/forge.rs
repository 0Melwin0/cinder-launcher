//! Forge and NeoForge.
//!
//! Versions:
//! - Forge: `{files}/net/minecraftforge/forge/maven-metadata.json` (game → builds)
//!   and `promotions_slim.json` (recommended/latest per game version).
//! - NeoForge: `{maven}/api/maven/versions/releases/net/neoforged/neoforge`.
//!   Build numbers encode the game version: `21.4.x` is 1.21.4, `21.0.x` is
//!   1.21, and from 2026 on `26.4.1.x` is 26.4.1 and `26.4.0.x` is 26.4.
//!
//! Installation reads the installer jar the way the official installer does.
//! Two profile formats exist:
//! - Old (Forge up to some 1.12.2 builds): `install_profile.json` has the
//!   launcher profile under `versionInfo` and names one jar to extract.
//! - Spec 1 (1.12.2 late builds onward, all NeoForge): the profile is a
//!   separate `version.json`, plus libraries and processors to run.

use crate::processors::{self, safe_join, Processor};
use crate::{check_profile_id, write_atomic, LoaderError, LoaderKind, LoaderVersion, Loaders};
use launcher_download::{Job, Progress};
use launcher_mc::maven::MavenCoord;
use launcher_mc::{Environment, Installed, Layout, VersionJson};
use serde::Deserialize;
use std::collections::HashMap;
use std::io::Read;
use std::path::Path;
use std::sync::Arc;

// ---- versions -------------------------------------------------------------

pub use crate::compare_versions as compare;

/// The Minecraft version a NeoForge build is for.
pub fn neoforge_game_version(build: &str) -> Option<String> {
    let core = build.split('-').next()?;
    let n: Vec<u32> = core.split('.').map(|p| p.parse().ok()).collect::<Option<_>>()?;
    match n.as_slice() {
        // Year-based (2026+): 26.4.1.x → 26.4.1, 26.4.0.x → 26.4.
        [year, minor, patch, _build] if *year >= 25 => {
            Some(if *patch == 0 { format!("{year}.{minor}") } else { format!("{year}.{minor}.{patch}") })
        }
        // 1.20.2–1.21.x: 21.4.x → 1.21.4, 21.0.x → 1.21.
        [major, minor, _build] if (20..25).contains(major) => {
            Some(if *minor == 0 { format!("1.{major}") } else { format!("1.{major}.{minor}") })
        }
        _ => None,
    }
}

#[derive(Deserialize)]
struct Promotions {
    promos: HashMap<String, String>,
}

pub(crate) async fn forge_versions(l: &Loaders, game: &str) -> Result<Vec<LoaderVersion>, LoaderError> {
    let dir = l.layout().meta().join("loaders");
    let meta: HashMap<String, Vec<String>> = l
        .fetch_json(
            &format!("{}/net/minecraftforge/forge/maven-metadata.json", l.endpoints.forge_files),
            &dir.join("forge-maven-metadata.json"),
        )
        .await?;
    let promos = l
        .fetch_json::<Promotions>(
            &format!("{}/net/minecraftforge/forge/promotions_slim.json", l.endpoints.forge_files),
            &dir.join("forge-promotions.json"),
        )
        .await
        .map(|p| p.promos)
        .unwrap_or_else(|e| {
            tracing::warn!(error = %e, "no Forge promotions; nothing will be marked recommended");
            HashMap::new()
        });
    let prefix = format!("{game}-");
    let mut builds: Vec<String> = meta
        .get(game)
        .map(|v| v.iter().filter_map(|b| b.strip_prefix(&prefix).map(str::to_string)).collect())
        .unwrap_or_default();
    builds.sort_by(|a, b| compare(b, a));
    let pick = promos
        .get(&format!("{game}-recommended"))
        .or_else(|| promos.get(&format!("{game}-latest")))
        .cloned()
        .or_else(|| builds.first().cloned());
    // Old builds carry a `-<game>` suffix that promotions leave out.
    let suffixed = pick.as_ref().map(|p| format!("{p}-{game}"));
    let mut out: Vec<LoaderVersion> = builds
        .into_iter()
        .map(|v| {
            let recommended = Some(&v) == pick.as_ref() || Some(&v) == suffixed.as_ref();
            LoaderVersion { recommended, stable: true, version: v }
        })
        .collect();
    crate::mark_recommended(&mut out);
    Ok(out)
}

#[derive(Deserialize)]
struct MavenVersions {
    versions: Vec<String>,
}

pub(crate) async fn neoforge_versions(l: &Loaders, game: &str) -> Result<Vec<LoaderVersion>, LoaderError> {
    let all: MavenVersions = l
        .fetch_json(
            &format!("{}/api/maven/versions/releases/net/neoforged/neoforge", l.endpoints.neoforge_maven),
            &l.layout().meta().join("loaders").join("neoforge-versions.json"),
        )
        .await?;
    let mut out: Vec<LoaderVersion> = all
        .versions
        .into_iter()
        .filter(|v| neoforge_game_version(v).as_deref() == Some(game))
        .map(|v| LoaderVersion { stable: !v.contains("beta") && !v.contains("alpha"), recommended: false, version: v })
        .collect();
    out.sort_by(|a, b| compare(&b.version, &a.version));
    crate::mark_recommended(&mut out);
    Ok(out)
}

// ---- installation -----------------------------------------------------------

fn installer_coord(kind: LoaderKind, game: &str, version: &str) -> (MavenCoord, String) {
    let (group, artifact, v) = match kind {
        LoaderKind::Forge => ("net.minecraftforge", "forge", format!("{game}-{version}")),
        _ => ("net.neoforged", "neoforge", version.to_string()),
    };
    let coord = MavenCoord {
        group: group.into(),
        artifact: artifact.into(),
        version: v,
        classifier: Some("installer".into()),
        extension: "jar".into(),
    };
    (coord.clone(), coord.path())
}

pub(crate) async fn install(
    l: &Loaders,
    kind: LoaderKind,
    game: &str,
    version: &str,
    vanilla: &Installed,
    java: &Path,
    progress: Arc<Progress>,
) -> Result<String, LoaderError> {
    let not_available = || LoaderError::NotAvailable { loader: kind.name(), version: version.into(), game: game.into() };
    if kind == LoaderKind::NeoForge && neoforge_game_version(version).as_deref() != Some(game) {
        return Err(not_available());
    }
    // Processors run with the data folder as working directory: every path
    // handed to them must be absolute.
    let abs = |p: &Path| std::path::absolute(p).map_err(|e| LoaderError::io(p, e));
    let layout = Layout::new(abs(l.layout().root())?);
    let java = &abs(java)?;
    let installer = std::path::absolute(fetch_installer(l, kind, game, version).await?).map_err(|e| LoaderError::io(layout.root(), e))?;

    // Unpack (blocking zip work).
    let work = layout.root().join("tmp").join(format!("installer-{}-{}", kind.slug(), std::process::id()));
    let plan = {
        let (layout, installer, work, game) = (layout.clone(), installer.clone(), work.clone(), game.to_string());
        tokio::task::spawn_blocking(move || unpack(&layout, &installer, &work, &game))
            .await
            .map_err(|e| LoaderError::Invalid(e.to_string()))?
    };
    let result = async {
        let plan = plan?;
        // Libraries the processors need.
        let jobs = layout_jobs(&layout, &plan.libraries);
        let report = l.engine.download_all(jobs, progress).await;
        if let Some((_, first)) = report.failed.first() {
            return Err(LoaderError::Invalid(format!(
                "{} installer libraries failed to download; first: {first}",
                report.failed.len()
            )));
        }
        if !plan.processors.is_empty() {
            let mut data = HashMap::from([
                ("SIDE".to_string(), "client".to_string()),
                ("MINECRAFT_JAR".to_string(), path_str(&layout.client_jar(&vanilla.version.id))),
                ("MINECRAFT_VERSION".to_string(), game.to_string()),
                ("ROOT".to_string(), path_str(layout.root())),
                ("INSTALLER".to_string(), path_str(&installer)),
                ("LIBRARY_DIR".to_string(), path_str(&layout.libraries())),
            ]);
            for (k, raw) in &plan.data {
                data.insert(k.clone(), processors::resolve_data_value(&layout, raw, &work)?);
            }
            let ctx = processors::Context { layout: &layout, java, data };
            processors::run_all(&ctx, &plan.processors).await?;
        }
        // Write the profile last: its presence means the install completed.
        write_atomic(&layout.version_json(&plan.id), &serde_json::to_vec_pretty(&plan.profile).expect("serializable"))?;
        Ok(plan.id)
    }
    .await;
    let _ = std::fs::remove_dir_all(&work);
    result
}

/// Download (or reuse) the installer jar.
pub(crate) async fn fetch_installer(l: &Loaders, kind: LoaderKind, game: &str, version: &str) -> Result<std::path::PathBuf, LoaderError> {
    let (_, rel) = installer_coord(kind, game, version);
    let base = match kind {
        LoaderKind::Forge => format!("{}/", l.endpoints.forge_maven),
        _ => format!("{}/releases/", l.endpoints.neoforge_maven),
    };
    let installer = l.layout().library(&rel);
    if let Err(e) = l.engine.download(Job::new(format!("{base}{rel}"), &installer)).await {
        let e = LoaderError::from(e);
        return Err(if e.is_not_found() {
            LoaderError::NotAvailable { loader: kind.name(), version: version.into(), game: game.into() }
        } else {
            e
        });
    }
    Ok(installer)
}

fn path_str(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

pub(crate) fn layout_jobs(layout: &Layout, libs: &[launcher_mc::ResolvedLibrary]) -> Vec<Job> {
    libs.iter()
        .filter_map(|lib| {
            let url = lib.url.as_ref()?;
            let mut job = Job::new(url, layout.library(&lib.path));
            if let Some(sha1) = &lib.sha1 {
                job = job.sha1(sha1);
            }
            job.size = lib.size;
            Some(job)
        })
        .collect()
}

/// What an installer asks for, after unpacking what it carries.
struct Plan {
    id: String,
    profile: serde_json::Value,
    libraries: Vec<launcher_mc::ResolvedLibrary>,
    data: Vec<(String, String)>,
    processors: Vec<Processor>,
}

fn unpack(layout: &Layout, installer: &Path, work: &Path, game: &str) -> Result<Plan, LoaderError> {
    let zerr = |reason: String| LoaderError::Zip { path: installer.to_path_buf(), reason };
    let file = std::fs::File::open(installer).map_err(|e| LoaderError::io(installer, e))?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| zerr(e.to_string()))?;
    let read = |zip: &mut zip::ZipArchive<std::fs::File>, name: &str| -> Result<Vec<u8>, LoaderError> {
        let mut entry = zip.by_name(name).map_err(|e| zerr(format!("{name}: {e}")))?;
        let mut buf = Vec::with_capacity(entry.size() as usize);
        entry.read_to_end(&mut buf).map_err(|e| zerr(e.to_string()))?;
        Ok(buf)
    };
    let json = |bytes: &[u8], what: &str| -> Result<serde_json::Value, LoaderError> {
        serde_json::from_slice(bytes).map_err(|e| LoaderError::Json { what: what.into(), source: e })
    };
    let install_profile = json(&read(&mut zip, "install_profile.json")?, "install_profile.json")?;

    // Old format.
    if let Some(version_info) = install_profile.get("versionInfo") {
        let mut profile = version_info.clone();
        fix_legacy_profile(&mut profile, game);
        let id = profile_id(&profile)?;
        let install = install_profile.get("install").ok_or_else(|| zerr("old profile has no install section".into()))?;
        let entry = install.get("filePath").and_then(|v| v.as_str()).ok_or_else(|| zerr("install.filePath missing".into()))?;
        let coord = install
            .get("path")
            .and_then(|v| v.as_str())
            .and_then(MavenCoord::parse)
            .ok_or_else(|| zerr("install.path missing".into()))?;
        let dest = layout.library(&coord.path());
        let bytes = read(&mut zip, entry)?;
        write_atomic(&dest, &bytes)?;
        return Ok(Plan { id, profile, libraries: vec![], data: vec![], processors: vec![] });
    }

    // Spec 1.
    let json_name = install_profile.get("json").and_then(|v| v.as_str()).unwrap_or("/version.json");
    let mut profile = json(&read(&mut zip, json_name.trim_start_matches('/'))?, json_name)?;
    let id = profile_id(&profile)?;
    match profile.get("inheritsFrom").and_then(|v| v.as_str()) {
        Some(parent) if parent != game => {
            return Err(LoaderError::Invalid(format!("installer is for Minecraft {parent}, not {game}")))
        }
        Some(_) => {}
        None => {
            profile["inheritsFrom"] = game.into();
        }
    }

    // Everything the installer carries under maven/ (its own jars, and for
    // some versions libraries with no download URL).
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(|e| zerr(e.to_string()))?;
        let Some(rel) = entry.name().strip_prefix("maven/").map(str::to_string) else { continue };
        if entry.is_dir() || rel.is_empty() {
            continue;
        }
        let dest = layout.library(&rel);
        if std::fs::metadata(&dest).is_ok_and(|m| m.len() == entry.size()) {
            continue;
        }
        let mut buf = Vec::with_capacity(entry.size() as usize);
        entry.read_to_end(&mut buf).map_err(|e| zerr(e.to_string()))?;
        write_atomic(&dest, &buf)?;
    }

    // Files the processors read (`data` values that start with '/').
    let mut data = Vec::new();
    if let Some(map) = install_profile.get("data").and_then(|v| v.as_object()) {
        for (key, sides) in map {
            let Some(raw) = sides.get("client").and_then(|v| v.as_str()) else { continue };
            if let Some(rel) = raw.strip_prefix('/') {
                let bytes = read(&mut zip, rel)?;
                write_atomic(&safe_join(work, rel), &bytes)?;
            }
            data.push((key.clone(), raw.to_string()));
        }
    }

    let libraries = match install_profile.get("libraries") {
        Some(libs) => {
            let holder: VersionJson = serde_json::from_value(serde_json::json!({ "id": "installer", "libraries": libs }))
                .map_err(|e| LoaderError::Json { what: "install_profile.json libraries".into(), source: e })?;
            installer_libraries(&holder)
        }
        None => vec![],
    };
    let processors: Vec<Processor> = match install_profile.get("processors") {
        Some(p) => serde_json::from_value(p.clone())
            .map_err(|e| LoaderError::Json { what: "install_profile.json processors".into(), source: e })?,
        None => vec![],
    };
    Ok(Plan { id, profile, libraries, data, processors })
}

/// Forge 47.3.x runs one tool with srgutils 0.4.3 and another with 0.5.6, so
/// no version may replace another here.
fn installer_libraries(holder: &VersionJson) -> Vec<launcher_mc::ResolvedLibrary> {
    holder.all_libraries(&Environment::current())
}

fn profile_id(profile: &serde_json::Value) -> Result<String, LoaderError> {
    let id = profile
        .get("id")
        .and_then(|v| v.as_str())
        .ok_or_else(|| LoaderError::Invalid("installer profile has no id".into()))?
        .to_string();
    check_profile_id(&id)?;
    Ok(id)
}

/// Old Forge profiles predate today's metadata: make them inherit from the
/// vanilla version, and move library URLs to the current HTTPS hosts.
fn fix_legacy_profile(profile: &mut serde_json::Value, game: &str) {
    profile["inheritsFrom"] = game.into();
    if let Some(obj) = profile.as_object_mut() {
        obj.remove("jar");
    }
    if let Some(libs) = profile.get_mut("libraries").and_then(|v| v.as_array_mut()) {
        for lib in libs {
            if let Some(url) = lib.get("url").and_then(|v| v.as_str()) {
                let fixed = url
                    .replace("http://files.minecraftforge.net/maven", "https://maven.minecraftforge.net")
                    .replace("https://files.minecraftforge.net/maven", "https://maven.minecraftforge.net")
                    .replace("http://", "https://");
                lib["url"] = fixed.into();
            }
        }
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use std::cmp::Ordering;

    #[test]
    fn neoforge_mapping() {
        assert_eq!(neoforge_game_version("26.4.1.3-beta").as_deref(), Some("26.4.1"));
        assert_eq!(neoforge_game_version("26.4.0.31-beta").as_deref(), Some("26.4"));
        assert_eq!(neoforge_game_version("21.4.156").as_deref(), Some("1.21.4"));
        assert_eq!(neoforge_game_version("21.0.167").as_deref(), Some("1.21"));
        assert_eq!(neoforge_game_version("20.2.86").as_deref(), Some("1.20.2"));
        assert_eq!(neoforge_game_version("garbage"), None);
    }

    #[test]
    fn ordering() {
        assert_eq!(compare("14.23.5.2860", "14.23.5.859"), Ordering::Greater);
        assert_eq!(compare("21.4.10-beta", "21.4.10"), Ordering::Less);
        assert_eq!(compare("26.4.1.3-beta", "26.4.1.2-beta"), Ordering::Greater);
    }

    #[test]
    fn installer_keeps_every_library_version() {
        let libs: Vec<_> = ["0.4.3", "0.4.9", "0.5.6"].iter().map(|v| serde_json::json!({ "name": format!("net.minecraftforge:srgutils:{v}") })).collect();
        let holder: VersionJson = serde_json::from_value(serde_json::json!({ "id": "installer", "libraries": libs })).unwrap();
        let got: Vec<_> = installer_libraries(&holder).into_iter().map(|l| l.coord.version).collect();
        assert_eq!(got, ["0.4.3", "0.4.9", "0.5.6"]);
        assert_eq!(holder.resolve_libraries(&Environment::current()).len(), 1, "the game's classpath still gets one");
    }

    #[test]
    fn legacy_profile_fixups() {
        let mut p = serde_json::json!({
            "id": "1.12.2-forge1.12.2-14.23.5.2847", "jar": "1.12.2",
            "libraries": [{"name": "a:b:1", "url": "http://files.minecraftforge.net/maven/"},
                          {"name": "c:d:1", "url": "http://repo.maven.apache.org/maven2"}]
        });
        fix_legacy_profile(&mut p, "1.12.2");
        assert_eq!(p["inheritsFrom"], "1.12.2");
        assert!(p.get("jar").is_none());
        assert_eq!(p["libraries"][0]["url"], "https://maven.minecraftforge.net/");
        assert_eq!(p["libraries"][1]["url"], "https://repo.maven.apache.org/maven2");
    }
}
