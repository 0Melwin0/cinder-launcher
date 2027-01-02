//! Content commands: search Modrinth/CurseForge, install into an instance
//! (with dependencies), list, enable/disable, remove and update.

use crate::state::AppState;
use launcher_auth::{KeyringStore, SecretStore, KEYRING_SERVICE};
use launcher_instance::Instance;
use launcher_mods::{ContentManager, InstallPlan, InstalledItem, Target, Update};
use launcher_providers::{ContentKind, Project, ProjectVersion, Provider, ProviderError, SearchPage, SearchQuery, VersionFilter};
use serde::Serialize;
use std::path::PathBuf;
use std::sync::Arc;
use tauri::{AppHandle, Emitter, State};
use tauri_plugin_opener::OpenerExt;

type Res<T> = Result<T, String>;
type S<'a> = State<'a, Arc<AppState>>;

/// Where the CurseForge key lives in the system keyring (never in a file).
const CF_KEY_ENTRY: &str = "curseforge-api-key";

/// Use this key for the CurseForge API and for downloads from its file servers.
fn use_key(state: &AppState, key: Option<String>) {
    use launcher_providers::curseforge::{FILE_DOMAIN, KEY_HEADER};
    state.providers.curseforge.set_key(key);
    state.engine.set_host_key(FILE_DOMAIN, KEY_HEADER, state.providers.curseforge.key().as_deref());
}

/// Load the CurseForge key once, on first use (keyring reads stay off the
/// startup path). `LAUNCHER_CURSEFORGE_API_KEY` wins if set.
pub(crate) async fn providers(state: &AppState) -> &launcher_providers::Providers {
    state
        .cf_key_loaded
        .get_or_init(|| async {
            let key = match std::env::var("LAUNCHER_CURSEFORGE_API_KEY").ok().filter(|k| !k.trim().is_empty()) {
                Some(k) => Some(k),
                None => tokio::task::spawn_blocking(|| KeyringStore::new(KEYRING_SERVICE).get(CF_KEY_ENTRY).ok().flatten())
                    .await
                    .ok()
                    .flatten(),
            };
            use_key(state, key);
        })
        .await;
    &state.providers
}

/// An instance or a server: both keep mods the same way.
pub(crate) async fn instance(state: &Arc<AppState>, id: &str) -> Res<Instance> {
    let (s, id) = (state.clone(), id.to_string());
    tokio::task::spawn_blocking(move || s.instances.get(&id).or_else(|e| s.servers.get(&id).map_err(|_| e)).map_err(|e| e.to_string()))
        .await
        .map_err(|e| e.to_string())?
}

pub(crate) fn manager(inst: &Instance) -> ContentManager {
    ContentManager::new(inst.game_dir(), inst.dir.join("content.json"))
}

pub(crate) fn target(inst: &Instance) -> Target {
    let kind = inst.config.loader.kind();
    Target {
        game_version: inst.config.game_version.clone(),
        loader: (kind != "vanilla").then(|| kind.to_string()),
    }
}

pub(crate) async fn list_items(inst: &Instance) -> Res<Vec<InstalledItem>> {
    let (cm, loader) = (manager(inst), target(inst).loader);
    tokio::task::spawn_blocking(move || cm.list(loader.as_deref()).map_err(|e| e.to_string()))
        .await
        .map_err(|e| e.to_string())?
}

/// Look up where the instance's files come from (names, pictures, updates).
pub(crate) async fn identify(state: &AppState, inst: &Instance) -> Res<()> {
    let items = list_items(inst).await?;
    launcher_mods::identify(providers(state).await, &manager(inst), &items).await.map(|_| ()).map_err(|e| e.to_string())
}

/// The picture inside a mod or pack file, as a data URL.
#[tauri::command]
pub async fn content_icon(state: S<'_>, instance_id: String, kind: ContentKind, filename: String) -> Res<Option<String>> {
    use base64::Engine as _;
    let cm = manager(&instance(&state, &instance_id).await?);
    let icon = tokio::task::spawn_blocking(move || cm.icon(kind, &filename)).await.map_err(|e| e.to_string())?.map_err(|e| e.to_string())?;
    Ok(icon.and_then(|b| Some(format!("data:{};base64,{}", launcher_mods::meta::image_type(&b)?, base64::engine::general_purpose::STANDARD.encode(b)))))
}

fn changed(app: &AppHandle, id: &str) {
    let _ = app.emit("content-changed", id);
    let _ = app.emit("instances-changed", ());
}

#[derive(Serialize)]
pub struct CurseForgeStatus {
    has_key: bool,
    /// Set by the environment variable, so Settings can't change it.
    from_env: bool,
}

#[tauri::command]
pub async fn curseforge_status(state: S<'_>) -> Res<CurseForgeStatus> {
    let p = providers(&state).await;
    Ok(CurseForgeStatus {
        has_key: p.curseforge.has_key(),
        from_env: std::env::var("LAUNCHER_CURSEFORGE_API_KEY").is_ok_and(|k| !k.trim().is_empty()),
    })
}

/// Save (or with an empty key, forget) the user's CurseForge API key. The
/// key is checked against the API before it is stored.
#[tauri::command]
pub async fn set_curseforge_key(state: S<'_>, key: String) -> Res<()> {
    providers(&state).await;
    let key = key.trim().to_string();
    if key.is_empty() {
        tokio::task::spawn_blocking(|| KeyringStore::new(KEYRING_SERVICE).delete(CF_KEY_ENTRY).map_err(|e| e.to_string()))
            .await
            .map_err(|e| e.to_string())??;
        use_key(&state, None);
        return Ok(());
    }
    let probe = launcher_providers::CurseForge::new(launcher_providers::http_client(), Some(key.clone()));
    // Only a refusal (or no answer at all) means the key can't be used. Any
    // other failure came after CurseForge accepted the key, so keep the key and
    // report that problem on its own.
    let after_auth = match probe.search(&SearchQuery { text: "jei".into(), limit: 1, ..Default::default() }).await {
        Ok(_) => None,
        Err(e @ (ProviderError::BadApiKey | ProviderError::Network { .. } | ProviderError::RateLimited { .. })) => return Err(e.to_string()),
        Err(e) => {
            tracing::warn!(error = %e, "CurseForge accepted the key, but the test search failed");
            Some(e.to_string())
        }
    };
    let k = key.clone();
    tokio::task::spawn_blocking(move || KeyringStore::new(KEYRING_SERVICE).set(CF_KEY_ENTRY, &k).map_err(|e| e.to_string()))
        .await
        .map_err(|e| e.to_string())??;
    use_key(&state, Some(key));
    match after_auth {
        None => Ok(()),
        Some(e) => Err(format!("The key was accepted and saved, but a test search then failed: {e}")),
    }
}

/// Categories to filter Discover by. Cached per provider and kind for the session.
#[tauri::command]
pub async fn content_categories(state: S<'_>, provider: Provider, kind: ContentKind) -> Res<Vec<launcher_providers::Category>> {
    let key = format!("{}:{}", provider.name(), kind.folder());
    if let Some(c) = state.categories.lock().unwrap().get(&key) {
        return Ok(c.clone());
    }
    let list = providers(&state).await.categories(provider, kind).await.map_err(|e| e.to_string())?;
    state.categories.lock().unwrap().insert(key, list.clone());
    Ok(list)
}

#[tauri::command]
pub async fn content_search(state: S<'_>, provider: Provider, query: SearchQuery) -> Res<SearchPage> {
    providers(&state).await.search(provider, &query).await.map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn content_project(state: S<'_>, provider: Provider, id: String) -> Res<Project> {
    providers(&state).await.project(provider, &id).await.map_err(|e| e.to_string())
}

/// Versions of a project: those that fit an instance, or a Minecraft version
/// and loader.
#[tauri::command]
pub async fn content_versions(
    state: S<'_>,
    provider: Provider,
    id: String,
    kind: ContentKind,
    instance_id: Option<String>,
    game_version: Option<String>,
    loader: Option<String>,
) -> Res<Vec<ProjectVersion>> {
    let filter = match instance_id {
        Some(i) => target(&instance(&state, &i).await?).filter(kind).map_err(|e| e.to_string())?,
        None => VersionFilter { game_version, loaders: loader.map(|l| kind.loader_filter(&l)).unwrap_or_default() },
    };
    providers(&state).await.versions(provider, &id, &filter).await.map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn content_list(state: S<'_>, instance_id: String) -> Res<Vec<InstalledItem>> {
    let inst = instance(&state, &instance_id).await?;
    let mut items = list_items(&inst).await?;
    if inst.dir.starts_with(state.servers.root()) {
        for i in items.iter_mut().filter(|i| i.client_only) {
            i.warnings.push("Only for players' own game. The server doesn't need it, and it may stop it from starting.".into());
        }
    }
    Ok(items)
}

/// Mods that popular packs combine with the installed ones.
#[tauri::command]
pub async fn content_suggest(state: S<'_>, instance_id: String) -> Res<launcher_mods::Suggestions> {
    let inst = instance(&state, &instance_id).await?;
    let Some(loader) = target(&inst).loader else { return Ok(Default::default()) };
    let items = list_items(&inst).await?;
    let server = inst.dir.starts_with(state.servers.root());
    state.pack_mods.suggest(providers(&state).await, &items, &inst.config.game_version, &loader, server).await.map_err(|e| e.to_string())
}

/// What installing a project would do (files, dependencies, conflicts).
#[tauri::command]
pub async fn content_plan(state: S<'_>, instance_id: String, provider: Provider, kind: ContentKind, project: String, version: Option<String>) -> Res<InstallPlan> {
    let inst = instance(&state, &instance_id).await?;
    let installed = list_items(&inst).await?;
    launcher_mods::plan_install(providers(&state).await, &installed, &target(&inst), provider, kind, &project, version.as_deref())
        .await
        .map_err(|e| e.to_string())
}

/// Plan and install, as a task in Downloads. Returns the installed file names.
#[tauri::command]
pub async fn content_install(app: AppHandle, state: S<'_>, instance_id: String, provider: Provider, kind: ContentKind, project: String, version: Option<String>) -> Res<Vec<String>> {
    let inst = instance(&state, &instance_id).await?;
    let installed = list_items(&inst).await?;
    let plan = launcher_mods::plan_install(providers(&state).await, &installed, &target(&inst), provider, kind, &project, version.as_deref())
        .await
        .map_err(|e| e.to_string())?;
    let title = plan.files.first().map(|f| f.title.clone()).unwrap_or_else(|| project.clone());
    run_plan(&app, &state, &inst, plan, format!("{title} → {}", inst.config.name)).await
}

pub(crate) async fn run_plan(app: &AppHandle, state: &AppState, inst: &Instance, plan: InstallPlan, title: String) -> Res<Vec<String>> {
    if plan.files.is_empty() {
        return Ok(vec![]);
    }
    let (task, progress) = state.tasks.start(title, Some(inst.config.id.clone()));
    let _ = app.emit("tasks-changed", ());
    let cm = manager(inst);
    let r = launcher_mods::apply(&plan, &cm, &state.engine, progress).await.map_err(|e| e.to_string());
    state.tasks.finish(task, r.as_ref().map(|_| ()).map_err(Clone::clone));
    let _ = app.emit("tasks-changed", ());
    changed(app, &inst.config.id);
    r
}

#[tauri::command]
pub async fn content_set_enabled(app: AppHandle, state: S<'_>, instance_id: String, kind: ContentKind, filename: String, enabled: bool) -> Res<()> {
    let inst = instance(&state, &instance_id).await?;
    manager(&inst).set_enabled(kind, &filename, enabled).map_err(|e| e.to_string())?;
    changed(&app, &instance_id);
    Ok(())
}

#[tauri::command]
pub async fn content_remove(app: AppHandle, state: S<'_>, instance_id: String, kind: ContentKind, filename: String) -> Res<()> {
    let inst = instance(&state, &instance_id).await?;
    manager(&inst).remove(kind, &filename).map_err(|e| e.to_string())?;
    changed(&app, &instance_id);
    Ok(())
}

#[tauri::command]
pub async fn content_updates(state: S<'_>, instance_id: String) -> Res<Vec<Update>> {
    let inst = instance(&state, &instance_id).await?;
    let items = list_items(&inst).await?;
    launcher_mods::check_updates(providers(&state).await, &manager(&inst), &items, &target(&inst))
        .await
        .map_err(|e| e.to_string())
}

/// Install the given updates (as returned by `content_updates`), by file name.
#[tauri::command]
pub async fn content_apply_updates(app: AppHandle, state: S<'_>, instance_id: String, filenames: Vec<String>) -> Res<Vec<String>> {
    let inst = instance(&state, &instance_id).await?;
    let items = list_items(&inst).await?;
    let p = providers(&state).await;
    let tgt = target(&inst);
    let updates = launcher_mods::check_updates(p, &manager(&inst), &items, &tgt).await.map_err(|e| e.to_string())?;
    let items = list_items(&inst).await?; // sources may have been adopted
    let mut plan = InstallPlan::default();
    for u in updates.iter().filter(|u| filenames.contains(&u.filename)) {
        let one = launcher_mods::plan_install(p, &items, &tgt, u.provider, u.kind, &u.project_id, Some(&u.latest.id))
            .await
            .map_err(|e| e.to_string())?;
        plan.files.extend(one.files);
    }
    let n = plan.files.len();
    run_plan(&app, &state, &inst, plan, format!("Updating {n} item(s) in {}", inst.config.name)).await
}

/// Copy files the user picked (for example manual CurseForge downloads).
#[tauri::command]
pub async fn content_add_files(app: AppHandle, state: S<'_>, instance_id: String, kind: ContentKind, paths: Vec<PathBuf>) -> Res<u32> {
    let inst = instance(&state, &instance_id).await?;
    let dir = manager(&inst).folder(kind);
    let n = tokio::task::spawn_blocking(move || -> Res<u32> {
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let mut n = 0;
        for p in paths {
            let name = p.file_name().and_then(|n| n.to_str()).ok_or("bad file name")?.to_string();
            launcher_mods::check_filename(&name).map_err(|e| e.to_string())?;
            let ok_ext = match kind {
                ContentKind::Mod => name.ends_with(".jar"),
                _ => name.ends_with(".zip"),
            };
            if !ok_ext {
                return Err(format!("{name}: expected a {} file", if kind == ContentKind::Mod { ".jar" } else { ".zip" }));
            }
            let tmp = dir.join(format!("{name}.part"));
            std::fs::copy(&p, &tmp).map_err(|e| format!("{}: {e}", p.display()))?;
            std::fs::rename(&tmp, dir.join(&name)).map_err(|e| e.to_string())?;
            n += 1;
        }
        Ok(n)
    })
    .await
    .map_err(|e| e.to_string())??;
    changed(&app, &instance_id);
    Ok(n)
}

#[tauri::command]
pub async fn open_content_folder(app: AppHandle, state: S<'_>, instance_id: String, kind: ContentKind) -> Res<()> {
    let inst = instance(&state, &instance_id).await?;
    let dir = manager(&inst).folder(kind);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    app.opener().open_path(dir.display().to_string(), None::<&str>).map_err(|e| e.to_string())
}
