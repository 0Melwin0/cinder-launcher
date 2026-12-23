//! Export an instance as a modpack. Mods, resource packs and shaders that the
//! target site knows are linked (downloaded by whoever installs the pack);
//! everything else, and the folders the player picks (configs, options), is
//! bundled into the archive.

use crate::curseforge::{Manifest, ManifestFile, McSection, ModLoader};
use crate::mrpack::{loader_key, Index, IndexFile};
use crate::{rel_key, safe_rel, PackError, PackFormat, PackLoader};
use launcher_mods::InstalledItem;
use launcher_providers::{Provider, Providers};
use serde::Serialize;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, serde::Deserialize)]
pub struct ExportOptions {
    pub format: PackFormat,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub author: String,
    pub game_version: String,
    pub loader: Option<PackLoader>,
    /// Files and folders to bundle, relative to the game folder
    /// (e.g. `config`, `options.txt`).
    #[serde(default)]
    pub include: Vec<String>,
    /// Memory to recommend (CurseForge packs only).
    pub memory_mb: Option<u32>,
}

#[derive(Clone, Debug, Serialize)]
pub struct ExportReport {
    pub path: PathBuf,
    /// Files linked to the site instead of bundled.
    pub linked: usize,
    /// Content files bundled because the site doesn't know them.
    pub bundled: Vec<String>,
    /// Disabled files, left out.
    pub left_out: Vec<String>,
    pub size: u64,
}

const MAX_BUNDLED_FILE: u64 = 512 * 1024 * 1024;

pub async fn export(game_dir: &Path, items: &[InstalledItem], opts: &ExportOptions, providers: &Providers, dest: &Path) -> Result<ExportReport, PackError> {
    if opts.name.trim().is_empty() {
        return Err(PackError::Invalid("Give the pack a name.".into()));
    }
    if opts.format == PackFormat::Prism {
        return Err(PackError::Invalid("Packs can be exported for Modrinth or CurseForge.".into()));
    }
    let enabled: Vec<&InstalledItem> = items.iter().filter(|i| i.enabled).collect();
    let left_out: Vec<String> = items.iter().filter(|i| !i.enabled).map(|i| format!("{}/{}", i.kind.folder(), i.filename)).collect();

    // Link what the site knows.
    let mut mr_files = Vec::new();
    let mut cf_files = Vec::new();
    let mut bundle: Vec<String> = Vec::new();
    match opts.format {
        PackFormat::Modrinth => {
            let hashes: Vec<String> = enabled.iter().map(|i| i.sha1.clone()).collect();
            let found = providers.modrinth.versions_by_hash(&hashes).await?;
            for i in &enabled {
                let path = format!("{}/{}", i.kind.folder(), i.filename);
                let file = found.get(&i.sha1).and_then(|v| v.files.iter().find(|f| f.sha1.as_deref() == Some(i.sha1.as_str())));
                match file {
                    Some(f) if f.url.is_some() && f.sha512.is_some() => mr_files.push(IndexFile {
                        path,
                        hashes: HashMap::from([("sha1".to_string(), i.sha1.clone()), ("sha512".to_string(), f.sha512.clone().unwrap())]),
                        env: None,
                        downloads: vec![f.url.clone().unwrap()],
                        file_size: i.size,
                    }),
                    _ => bundle.push(path),
                }
            }
        }
        PackFormat::CurseForge | PackFormat::Prism => {
            for i in &enabled {
                let path = format!("{}/{}", i.kind.folder(), i.filename);
                let ids = i
                    .source
                    .as_ref()
                    .filter(|s| s.provider == Provider::CurseForge)
                    .and_then(|s| Some((s.project_id.parse::<u64>().ok()?, s.version_id.parse::<u64>().ok()?)));
                match ids {
                    Some((project_id, file_id)) => cf_files.push(ManifestFile { project_id, file_id, required: true }),
                    None => bundle.push(path),
                }
            }
        }
    }
    let linked = mr_files.len() + cf_files.len();
    let content_bundled = bundle.clone();
    let linked_paths: HashSet<String> = enabled.iter().map(|i| format!("{}/{}", i.kind.folder(), i.filename)).filter(|p| !bundle.contains(p)).collect();

    // Extra files and folders the player chose.
    for inc in &opts.include {
        let Some(rel) = safe_rel(inc) else {
            return Err(PackError::Invalid(format!("{inc} is not inside the instance")));
        };
        let full = game_dir.join(&rel);
        let mut found = Vec::new();
        walk(&full, &mut found);
        for f in found {
            let Ok(r) = f.strip_prefix(game_dir) else { continue };
            let key = rel_key(r);
            // Disabled content stays out even inside an included folder.
            if !linked_paths.contains(&key) && !bundle.contains(&key) && !key.ends_with(".disabled") {
                bundle.push(key);
            }
        }
    }

    let manifest: (String, Vec<u8>) = match opts.format {
        PackFormat::Modrinth => {
            let mut deps = BTreeMap::from([("minecraft".to_string(), opts.game_version.clone())]);
            if let Some(l) = &opts.loader {
                let key = loader_key(&l.kind).ok_or_else(|| PackError::Invalid(format!("unknown loader {}", l.kind)))?;
                deps.insert(key.to_string(), l.version.clone());
            }
            let index = Index {
                format_version: 1,
                game: "minecraft".into(),
                version_id: opts.version.clone(),
                name: opts.name.clone(),
                summary: (!opts.summary.is_empty()).then(|| opts.summary.clone()),
                files: mr_files,
                dependencies: deps,
            };
            ("modrinth.index.json".into(), serde_json::to_vec_pretty(&index).expect("serializable"))
        }
        PackFormat::CurseForge | PackFormat::Prism => {
            let m = Manifest {
                minecraft: McSection {
                    version: opts.game_version.clone(),
                    mod_loaders: opts.loader.iter().map(|l| ModLoader { id: format!("{}-{}", l.kind, l.version), primary: true }).collect(),
                    recommended_ram: opts.memory_mb,
                },
                manifest_type: "minecraftModpack".into(),
                manifest_version: 1,
                name: opts.name.clone(),
                version: opts.version.clone(),
                author: opts.author.clone(),
                files: cf_files,
                overrides: "overrides".into(),
            };
            ("manifest.json".into(), serde_json::to_vec_pretty(&m).expect("serializable"))
        }
    };

    let (game, dest_path) = (game_dir.to_path_buf(), dest.to_path_buf());
    let size = tokio::task::spawn_blocking(move || write_zip(&dest_path, &manifest, &game, &bundle))
        .await
        .map_err(|e| PackError::Invalid(e.to_string()))??;
    Ok(ExportReport { path: dest.to_path_buf(), linked, bundled: content_bundled, left_out, size })
}

fn walk(path: &Path, out: &mut Vec<PathBuf>) {
    if path.is_file() {
        out.push(path.to_path_buf());
    } else if let Ok(entries) = std::fs::read_dir(path) {
        for e in entries.flatten() {
            walk(&e.path(), out);
        }
    }
}

fn write_zip(dest: &Path, manifest: &(String, Vec<u8>), game_dir: &Path, bundle: &[String]) -> Result<u64, PackError> {
    let tmp = dest.with_extension("part");
    let file = std::fs::File::create(&tmp).map_err(|e| PackError::io(&tmp, e))?;
    let mut zip = zip::ZipWriter::new(file);
    let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated).large_file(true);
    zip.start_file(manifest.0.as_str(), opts)?;
    zip.write_all(&manifest.1).map_err(|e| PackError::io(&tmp, e))?;
    for key in bundle {
        let src = game_dir.join(safe_rel(key).expect("built from safe paths"));
        let meta = std::fs::metadata(&src).map_err(|e| PackError::io(&src, e))?;
        if meta.len() > MAX_BUNDLED_FILE {
            return Err(PackError::Invalid(format!("{key} is larger than 512 MB; leave it out")));
        }
        zip.start_file(format!("overrides/{key}"), opts)?;
        let mut f = std::fs::File::open(&src).map_err(|e| PackError::io(&src, e))?;
        std::io::copy(&mut f, &mut zip).map_err(|e| PackError::io(&src, e))?;
    }
    zip.finish()?;
    std::fs::rename(&tmp, dest).map_err(|e| PackError::io(dest, e))?;
    Ok(std::fs::metadata(dest).map(|m| m.len()).unwrap_or(0))
}
