//! Modpack commands: preview a pack (file or from Modrinth/CurseForge),
//! install it as a new instance, update it with a preview, export one.

use crate::content::{identify, instance, list_items, providers};
use crate::game;
use crate::state::AppState;
use launcher_instance::{Instance, Loader};
use launcher_modpacks::{ExportOptions, ExportReport, MissingFile, PackFormat, PackInfo, PackLoader, PackLock, PackSource, UpdatePlan};
use launcher_providers::{ProjectVersion, Provider, VersionFilter};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tauri::{AppHandle, Emitter, State};

type Res<T> = Result<T, String>;
type S<'a> = State<'a, Arc<AppState>>;

fn cache_dir(state: &AppState) -> PathBuf {
    state.layout.root().join("cache").join("packs")
}

fn loader_from(l: &Option<PackLoader>) -> Res<Loader> {
    Ok(match l {
        None => Loader::Vanilla,
        Some(l) => {
            let version = l.version.clone();
            match l.kind.as_str() {
                "fabric" => Loader::Fabric { version },
                "quilt" => Loader::Quilt { version },
                "forge" => Loader::Forge { version },
                "neoforge" => Loader::NeoForge { version },
                other => return Err(format!("This pack needs the {other} loader, which Cinder doesn't support.")),
            }
        }
    })
}

fn loader_to(l: &Loader) -> Option<PackLoader> {
    game::loader_of(l).map(|(_, v)| PackLoader { kind: l.kind().to_string(), version: v.to_string() })
}

/// A pack ready to install or update to, with what the player should know.
#[derive(Serialize)]
pub struct PackPreview {
    path: String,
    info: PackInfo,
    source: Option<PackSource>,
    /// This computer's memory, to judge the pack's recommendation by.
    system_memory_mb: u32,
}

pub(crate) fn system_memory_mb() -> u32 {
    let mut s = sysinfo::System::new();
    s.refresh_memory();
    (s.total_memory() / (1024 * 1024)) as u32
}

async fn read(state: &AppState, path: &Path) -> Res<PackInfo> {
    launcher_modpacks::read_pack(path, providers(state).await).await.map_err(|e| e.to_string())
}

/// Read a pack file the player picked.
#[tauri::command]
pub async fn pack_read_file(state: S<'_>, path: String) -> Res<PackPreview> {
    let info = read(&state, Path::new(&path)).await?;
    Ok(PackPreview { path, info, source: None, system_memory_mb: system_memory_mb() })
}

async fn pick_version(state: &AppState, provider: Provider, project: &str, version_id: Option<&str>) -> Res<ProjectVersion> {
    let versions = providers(state).await.versions(provider, project, &VersionFilter::default()).await.map_err(|e| e.to_string())?;
    match version_id {
        Some(v) => versions.into_iter().find(|x| x.id == v).ok_or_else(|| "That version of the pack no longer exists.".to_string()),
        None => versions.into_iter().next().ok_or_else(|| "This pack has no versions yet.".to_string()),
    }
}

async fn fetch(app: &AppHandle, state: &AppState, provider: Provider, project: &str, title: &str, version: &ProjectVersion) -> Res<PathBuf> {
    let (task, progress) = state.tasks.start(format!("Fetching {title} {}", version.version_number), None);
    let _ = app.emit("tasks-changed", ());
    let r = launcher_modpacks::download_pack(version, &cache_dir(state).join(provider.name()).join(project), &state.engine, progress)
        .await
        .map_err(|e| e.to_string());
    state.tasks.finish(task, r.as_ref().map(|_| ()).map_err(Clone::clone));
    let _ = app.emit("tasks-changed", ());
    r
}

/// Download a pack version from Modrinth or CurseForge and read it.
#[tauri::command]
pub async fn pack_fetch(
    app: AppHandle,
    state: S<'_>,
    provider: Provider,
    project_id: String,
    version_id: Option<String>,
    title: String,
    icon_url: Option<String>,
) -> Res<PackPreview> {
    let version = pick_version(&state, provider, &project_id, version_id.as_deref()).await?;
    let path = fetch(&app, &state, provider, &project_id, &title, &version).await?;
    let info = read(&state, &path).await?;
    let source = PackSource { provider, project_id, version_id: version.id, title, icon_url };
    Ok(PackPreview { path: path.display().to_string(), info, source: Some(source), system_memory_mb: system_memory_mb() })
}

fn in_cache(state: &AppState, path: &Path) -> bool {
    path.starts_with(cache_dir(state))
}

async fn save_icon(state: &AppState, inst: &Instance, url: &str) -> Res<()> {
    let ext = match url.rsplit('.').next().map(|e| e.to_ascii_lowercase()) {
        Some(e) if matches!(e.as_str(), "png" | "jpg" | "jpeg" | "webp" | "gif") => e,
        _ => "png".into(),
    };
    let bytes = launcher_providers::http_client().get(url).send().await.and_then(|r| r.error_for_status()).map_err(|e| e.to_string())?;
    let bytes = bytes.bytes().await.map_err(|e| e.to_string())?;
    if bytes.len() > 4 * 1024 * 1024 {
        return Err("icon too large".into());
    }
    std::fs::write(inst.dir.join(format!("icon.{ext}")), &bytes).map_err(|e| e.to_string())?;
    state.instances.update(&inst.config.id, |c| c.icon = Some(format!("custom:{ext}"))).map_err(|e| e.to_string())?;
    Ok(())
}

/// Install a previewed pack as a new instance. Returns the instance id at
/// once; the downloads run as a task. If they fail, the half-made instance
/// is deleted. `memory_mb` is the maximum memory the player settled on (none =
/// the launcher's default).
#[tauri::command]
pub async fn pack_install(app: AppHandle, state: S<'_>, path: String, source: Option<PackSource>, name: Option<String>, memory_mb: Option<u32>) -> Res<String> {
    let pack = PathBuf::from(&path);
    let info = read(&state, &pack).await?;
    let loader = loader_from(&info.loader)?;
    let name = name.map(|n| n.trim().to_string()).filter(|n| !n.is_empty()).unwrap_or_else(|| info.name.clone());
    let s = state.inner().clone();
    let (n, v) = (name.clone(), info.game_version.clone());
    let memory = memory_mb.filter(|m| *m > 0).map(|m| m.clamp(512, 65536));
    let min = info.min_memory_mb.filter(|m| memory.is_some_and(|max| *m <= max));
    let (args, notes) = (launcher_launch::split_command(&info.jvm_args), info.notes.clone());
    let inst = tokio::task::spawn_blocking(move || {
        let inst = s.instances.create(&n, &v, loader).map_err(|e| e.to_string())?;
        s.instances
            .update(&inst.config.id, |c| {
                c.java.max_memory_mb = memory;
                c.java.min_memory_mb = min;
                c.java.jvm_args = args;
                c.notes = notes;
            })
            .map_err(|e| e.to_string())
    })
        .await
        .map_err(|e| e.to_string())??;
    let _ = app.emit("instances-changed", ());

    let (app2, s2, inst2) = (app.clone(), state.inner().clone(), inst.clone());
    tauri::async_runtime::spawn(async move {
        let (task, progress) = s2.tasks.start(format!("Installing {name}"), Some(inst2.config.id.clone()));
        let _ = app2.emit("tasks-changed", ());
        let r = launcher_modpacks::install(&pack, &info, &inst2.dir, &inst2.game_dir(), source.clone(), &s2.engine, progress)
            .await
            .map_err(|e| e.to_string());
        s2.tasks.finish(task, r.as_ref().map(|_| ()).map_err(Clone::clone));
        let _ = app2.emit("tasks-changed", ());
        match r {
            Err(e) => {
                tracing::warn!(error = %e, "pack install failed; deleting the instance");
                if let Err(e) = s2.instances.delete(&inst2.config.id) {
                    tracing::warn!(error = %e, "could not delete the failed pack instance");
                }
                let _ = app2.emit("instances-changed", ());
            }
            Ok(_) => {
                if let Some(url) = source.as_ref().and_then(|s| s.icon_url.as_deref()) {
                    if let Err(e) = save_icon(&s2, &inst2, url).await {
                        tracing::info!(error = %e, "pack icon not saved");
                    }
                }
                if let Some(png) = launcher_modpacks::pack_icon(&pack, &info) {
                    let saved = std::fs::write(inst2.dir.join("icon.png"), png).map_err(|e| e.to_string());
                    if let Err(e) = saved.and_then(|_| s2.instances.update(&inst2.config.id, |c| c.icon = Some("custom:png".into())).map_err(|e| e.to_string())) {
                        tracing::info!(error = %e, "pack icon not saved");
                    }
                }
                if in_cache(&s2, &pack) {
                    let _ = std::fs::remove_file(&pack);
                }
                let _ = app2.emit("instances-changed", ());
                let _ = app2.emit("content-changed", &inst2.config.id);
                // Names and pictures for the mods; without them they show what their files say.
                if let Err(e) = identify(&s2, &inst2).await {
                    tracing::info!(error = %e, "could not look up the pack's mods");
                }
                let _ = app2.emit("content-changed", &inst2.config.id);
                if let Err(e) = game::prepare_instance(&app2, &s2, &inst2, false).await {
                    tracing::warn!(error = %e, "preparing pack instance failed");
                }
            }
        }
    });
    Ok(inst.config.id)
}

#[derive(Serialize)]
pub struct PackStatus {
    name: String,
    version: String,
    format: PackFormat,
    source: Option<PackSource>,
    files: usize,
    configs: usize,
    /// Memory the pack recommends.
    memory_mb: Option<u32>,
    system_memory_mb: u32,
    /// CurseForge files the instance doesn't have yet.
    missing: Vec<MissingFile>,
}

/// The pack an instance was installed from, if any.
#[tauri::command]
pub async fn pack_status(state: S<'_>, instance_id: String) -> Res<Option<PackStatus>> {
    let inst = instance(&state, &instance_id).await?;
    Ok(PackLock::load(&inst.dir).map(|l| PackStatus {
        files: l.files.len() + l.overrides.keys().filter(|k| is_content(k)).count(),
        configs: l.overrides.keys().filter(|k| !is_content(k)).count(),
        memory_mb: l.memory_mb,
        system_memory_mb: system_memory_mb(),
        missing: l.still_missing(&inst.game_dir()),
        name: l.name,
        version: l.version,
        format: l.pack_format,
        source: l.source,
    }))
}

/// A mod or pack among the files the pack brings itself.
fn is_content(path: &str) -> bool {
    ["mods/", "resourcepacks/", "shaderpacks/"].iter().any(|d| path.strip_prefix(d).is_some_and(|f| !f.contains('/')))
}

/// Download the CurseForge files the instance still misses. Returns how many
/// can only be had from the website.
#[tauri::command]
pub async fn pack_get_missing(app: AppHandle, state: S<'_>, instance_id: String) -> Res<usize> {
    if state.running.lock().unwrap().contains_key(&instance_id) {
        return Err("Close the game before you add its mods.".into());
    }
    let inst = instance(&state, &instance_id).await?;
    let p = providers(&state).await;
    if !p.curseforge.has_key() {
        return Err("This needs a CurseForge API key. Add yours in Settings → Accounts & services.".into());
    }
    let (task, progress) = state.tasks.start(format!("Missing mods → {}", inst.config.name), Some(instance_id.clone()));
    let _ = app.emit("tasks-changed", ());
    let r = launcher_modpacks::fetch_missing(&inst.dir, &inst.game_dir(), p, &state.engine, progress).await.map_err(|e| e.to_string());
    state.tasks.finish(task, r.as_ref().map(|_| ()).map_err(Clone::clone));
    let _ = app.emit("tasks-changed", ());
    let _ = app.emit("instances-changed", ());
    let _ = app.emit("content-changed", &instance_id);
    Ok(r?.len())
}

/// Stop listing the missing files.
#[tauri::command]
pub async fn pack_dismiss_missing(state: S<'_>, instance_id: String) -> Res<()> {
    let inst = instance(&state, &instance_id).await?;
    let mut lock = PackLock::load(&inst.dir).ok_or("This instance wasn't installed from a modpack.")?;
    lock.missing.clear();
    lock.save(&inst.dir).map_err(|e| e.to_string())
}

/// Versions of the instance's pack, newest first.
#[tauri::command]
pub async fn pack_versions(state: S<'_>, instance_id: String) -> Res<Vec<ProjectVersion>> {
    let inst = instance(&state, &instance_id).await?;
    let src = PackLock::load(&inst.dir).and_then(|l| l.source).ok_or("This instance wasn't installed from Modrinth or CurseForge.")?;
    providers(&state).await.versions(src.provider, &src.project_id, &VersionFilter::default()).await.map_err(|e| e.to_string())
}

#[derive(Serialize)]
pub struct UpdatePreview {
    path: String,
    source: Option<PackSource>,
    plan: UpdatePlan,
}

/// What updating would change. Give `version_id` for a version from the
/// pack's site, or `path` for a pack file.
#[tauri::command]
pub async fn pack_plan_update(app: AppHandle, state: S<'_>, instance_id: String, version_id: Option<String>, path: Option<String>) -> Res<UpdatePreview> {
    let inst = instance(&state, &instance_id).await?;
    let lock = PackLock::load(&inst.dir).ok_or("This instance wasn't installed from a modpack.")?;
    let (pack, source) = match path {
        Some(p) => {
            // A file: whatever it is, it's no longer a known site version.
            let source = lock.source.clone().map(|s| PackSource { version_id: String::new(), ..s });
            (PathBuf::from(p), source)
        }
        None => {
            let src = lock.source.clone().ok_or("Pick a pack file to update from.")?;
            let version = pick_version(&state, src.provider, &src.project_id, version_id.as_deref()).await?;
            let p = fetch(&app, &state, src.provider, &src.project_id, &src.title, &version).await?;
            (p, Some(PackSource { version_id: version.id, ..src }))
        }
    };
    let info = read(&state, &pack).await?;
    let (game, pk) = (inst.game_dir(), pack.clone());
    let plan = tokio::task::spawn_blocking(move || launcher_modpacks::plan_update(&lock, &info, &pk, &game))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())?;
    Ok(UpdatePreview { path: pack.display().to_string(), source, plan })
}

#[tauri::command]
pub async fn pack_apply_update(app: AppHandle, state: S<'_>, instance_id: String, path: String, source: Option<PackSource>) -> Res<UpdatePlan> {
    if state.running.lock().unwrap().contains_key(&instance_id) {
        return Err("Close the game before updating its pack.".into());
    }
    let inst = instance(&state, &instance_id).await?;
    let lock = PackLock::load(&inst.dir).ok_or("This instance wasn't installed from a modpack.")?;
    let pack = PathBuf::from(&path);
    let info = read(&state, &pack).await?;
    let loader = loader_from(&info.loader)?;
    let (task, progress) = state.tasks.start(format!("Updating {} to {}", inst.config.name, info.version), Some(instance_id.clone()));
    let _ = app.emit("tasks-changed", ());
    let r = launcher_modpacks::apply_update(&lock, &info, &pack, &inst.dir, &inst.game_dir(), source, &state.engine, progress)
        .await
        .map_err(|e| e.to_string());
    state.tasks.finish(task, r.as_ref().map(|_| ()).map_err(Clone::clone));
    let _ = app.emit("tasks-changed", ());
    let plan = r?;
    let (s, id, gv) = (state.inner().clone(), instance_id.clone(), info.game_version.clone());
    let inst = tokio::task::spawn_blocking(move || {
        s.instances.update(&id, |c| {
            c.game_version = gv;
            c.loader = loader;
        })
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())?;
    if in_cache(&state, &pack) {
        let _ = std::fs::remove_file(&pack);
    }
    let _ = app.emit("instances-changed", ());
    let _ = app.emit("content-changed", &instance_id);
    if plan.game_version.is_some() || plan.loader.is_some() {
        let (app2, s2) = (app.clone(), state.inner().clone());
        tauri::async_runtime::spawn(async move {
            if let Err(e) = game::prepare_instance(&app2, &s2, &inst, false).await {
                tracing::warn!(error = %e, "preparing updated pack failed");
            }
        });
    }
    Ok(plan)
}

#[derive(Serialize)]
pub struct GameEntry {
    name: String,
    dir: bool,
}

/// Top-level files and folders of the game folder, to choose what an export bundles.
#[tauri::command]
pub async fn instance_game_entries(state: S<'_>, instance_id: String) -> Res<Vec<GameEntry>> {
    let inst = instance(&state, &instance_id).await?;
    let mut out: Vec<GameEntry> = std::fs::read_dir(inst.game_dir())
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| Some(GameEntry { name: e.file_name().to_str()?.to_string(), dir: e.file_type().ok()?.is_dir() }))
        .filter(|e| !e.name.starts_with('.'))
        .collect();
    out.sort_by(|a, b| b.dir.cmp(&a.dir).then(a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    Ok(out)
}

#[derive(Deserialize)]
pub struct ExportRequest {
    format: PackFormat,
    name: String,
    version: String,
    #[serde(default)]
    summary: String,
    #[serde(default)]
    author: String,
    #[serde(default)]
    include: Vec<String>,
}

#[tauri::command]
pub async fn pack_export(state: S<'_>, instance_id: String, request: ExportRequest, dest: String) -> Res<ExportReport> {
    let inst = instance(&state, &instance_id).await?;
    let items = list_items(&inst).await?;
    let opts = ExportOptions {
        format: request.format,
        name: request.name,
        version: request.version,
        summary: request.summary,
        author: request.author,
        game_version: inst.config.game_version.clone(),
        loader: loader_to(&inst.config.loader),
        include: request.include,
        memory_mb: inst.config.java.max_memory_mb,
    };
    launcher_modpacks::export(&inst.game_dir(), &items, &opts, providers(&state).await, Path::new(&dest))
        .await
        .map_err(|e| e.to_string())
}
