//! Commands invoked from the UI. Blocking disk/database work runs on the
//! blocking pool so the IPC thread stays free.

use crate::game::{self, LaunchAs, LogView};
use crate::settings::Settings;
use crate::state::AppState;
use crate::tasks::TaskView;
use base64::Engine as _;
use launcher_instance::{InstanceConfig, InstanceSummary, ListQuery, Loader};
use launcher_mc::manifest::VersionKind;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Arc;
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_opener::OpenerExt;

/// Errors cross the IPC boundary as plain messages.
#[derive(Debug, Serialize)]
pub struct CmdError(String);

impl<E: std::fmt::Display> From<E> for CmdError {
    fn from(e: E) -> Self {
        CmdError(e.to_string())
    }
}

type Res<T> = Result<T, CmdError>;
type S<'a> = State<'a, Arc<AppState>>;

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T, String> + Send + 'static) -> Res<T> {
    Ok(tokio::task::spawn_blocking(f).await??)
}

// ---- app ------------------------------------------------------------------

#[derive(Serialize)]
pub struct AppInfo {
    version: String,
    data_dir: String,
    ready_ms: Option<u64>,
    dev_offline: bool,
}

/// Called by the UI after its first render: shows the window (it starts hidden
/// to avoid a white flash) and records the startup time.
#[tauri::command]
pub fn app_ready(app: AppHandle, state: S<'_>) -> AppInfo {
    let ms = state.started.elapsed().as_millis() as u64;
    let ready = *state.ready_ms.lock().unwrap().get_or_insert(ms);
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.set_focus();
    }
    tracing::info!(ready_ms = ready, "UI ready");
    app_info_inner(&app, &state)
}

#[tauri::command]
pub fn app_info(app: AppHandle, state: S<'_>) -> AppInfo {
    app_info_inner(&app, &state)
}

fn app_info_inner(app: &AppHandle, state: &AppState) -> AppInfo {
    AppInfo {
        version: app.package_info().version.to_string(),
        data_dir: state.layout.root().display().to_string(),
        ready_ms: *state.ready_ms.lock().unwrap(),
        dev_offline: game::dev_offline(),
    }
}

// ---- instances ------------------------------------------------------------

#[tauri::command]
pub async fn list_instances(state: S<'_>, query: ListQuery) -> Res<Vec<InstanceSummary>> {
    let s = state.inner().clone();
    blocking(move || s.instances.list(&query).map_err(|e| e.to_string())).await
}

#[tauri::command]
pub async fn categories(state: S<'_>) -> Res<Vec<String>> {
    let s = state.inner().clone();
    blocking(move || s.instances.categories().map_err(|e| e.to_string())).await
}

#[tauri::command]
pub async fn sync_instances(app: AppHandle, state: S<'_>) -> Res<()> {
    let s = state.inner().clone();
    let stats = blocking(move || {
        let servers = s.servers.sync().map_err(|e| e.to_string())?;
        let mut all = s.instances.sync().map_err(|e| e.to_string())?;
        all.updated += servers.updated + crate::servers::fill_icons(&s);
        all.removed += servers.removed;
        Ok(all)
    })
    .await?;
    if stats.updated > 0 || stats.removed > 0 {
        let _ = app.emit("instances-changed", ());
    }
    Ok(())
}

#[derive(Serialize)]
pub struct InstanceDetails {
    config: InstanceConfig,
    dir: String,
    game_dir: String,
    mod_count: u32,
    running: bool,
    busy: bool,
}

#[tauri::command]
pub async fn get_instance(state: S<'_>, id: String) -> Res<InstanceDetails> {
    let s = state.inner().clone();
    let inst = {
        let id = id.clone();
        blocking(move || s.instances.get(&id).map_err(|e| e.to_string())).await?
    };
    Ok(InstanceDetails {
        mod_count: inst.mod_count(),
        dir: inst.dir.display().to_string(),
        game_dir: inst.game_dir().display().to_string(),
        running: state.running.lock().unwrap().contains_key(&id),
        busy: state.tasks.running_for(&id),
        config: inst.config,
    })
}

#[tauri::command]
pub async fn create_instance(app: AppHandle, state: S<'_>, name: String, version: String, loader: Option<Loader>) -> Res<String> {
    let loader = loader.unwrap_or_default();
    if let Some((_, v)) = game::loader_of(&loader) {
        if v.trim().is_empty() {
            return Err("Pick a loader version".into());
        }
    }
    let s = state.inner().clone();
    let (n, v) = (name.clone(), version.clone());
    let inst = blocking(move || s.instances.create(&n, &v, loader).map_err(|e| e.to_string())).await?;
    let _ = app.emit("instances-changed", ());
    // Download game, Java and loader right away so the first launch is instant.
    let (app2, s2, inst2) = (app.clone(), state.inner().clone(), inst.clone());
    tauri::async_runtime::spawn(async move {
        if let Err(e) = game::prepare_instance(&app2, &s2, &inst2, false).await {
            tracing::warn!(error = %e, "preparing new instance failed");
        }
    });
    Ok(inst.config.id)
}

/// Loader releases for a Minecraft version, newest first.
#[tauri::command]
pub async fn loader_versions(state: S<'_>, loader: String, game: String) -> Res<Vec<launcher_loaders::LoaderVersion>> {
    let kind = launcher_loaders::LoaderKind::parse(&loader).ok_or_else(|| format!("unknown loader {loader}"))?;
    Ok(state.loaders.versions(kind, &game).await?)
}

/// Partial update; absent fields are left unchanged. To clear a value send an
/// empty string, `0`, or `[0, 0]` (serde cannot tell `null` from absent).
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct InstancePatch {
    name: Option<String>,
    favorite: Option<bool>,
    category: Option<String>,
    icon: Option<String>,
    notes: Option<String>,
    java_path: Option<String>,
    min_memory_mb: Option<u32>,
    max_memory_mb: Option<u32>,
    jvm_args: Option<String>,
    resolution: Option<(u32, u32)>,
    /// Replaces all launch overrides at once.
    launch: Option<launcher_instance::LaunchOverrides>,
}

fn non_empty(s: String) -> Option<String> {
    let s = s.trim().to_string();
    (!s.is_empty()).then_some(s)
}

#[tauri::command]
pub async fn update_instance(app: AppHandle, state: S<'_>, id: String, patch: InstancePatch) -> Res<InstanceConfig> {
    let s = state.inner().clone();
    let inst = blocking(move || {
        s.instances
            .update(&id, |c| {
                if let Some(v) = patch.name {
                    c.name = v;
                }
                if let Some(v) = patch.favorite {
                    c.favorite = v;
                }
                if let Some(v) = patch.category {
                    c.category = non_empty(v);
                }
                if let Some(v) = patch.icon {
                    c.icon = non_empty(v);
                }
                if let Some(v) = patch.notes {
                    c.notes = v;
                }
                if let Some(v) = patch.java_path {
                    c.java.path = non_empty(v).map(PathBuf::from);
                }
                if let Some(v) = patch.min_memory_mb {
                    c.java.min_memory_mb = (v > 0).then_some(v);
                }
                if let Some(v) = patch.max_memory_mb {
                    c.java.max_memory_mb = (v > 0).then_some(v);
                }
                if let Some(v) = patch.jvm_args {
                    c.java.jvm_args = launcher_launch::split_command(&v);
                }
                if let Some(v) = patch.resolution {
                    c.resolution = (v.0 > 0 && v.1 > 0).then_some(v);
                }
                if let Some(v) = patch.launch {
                    c.launch = v;
                }
            })
            .map_err(|e| e.to_string())
    })
    .await?;
    let _ = app.emit("instances-changed", ());
    Ok(inst.config)
}

#[tauri::command]
pub async fn clone_instance(app: AppHandle, state: S<'_>, id: String, name: String) -> Res<String> {
    let s = state.inner().clone();
    let inst = blocking(move || s.instances.clone_instance(&id, &name).map_err(|e| e.to_string())).await?;
    let _ = app.emit("instances-changed", ());
    Ok(inst.config.id)
}

#[tauri::command]
pub async fn delete_instance(app: AppHandle, state: S<'_>, id: String) -> Res<()> {
    if state.running.lock().unwrap().contains_key(&id) {
        return Err(CmdError("Stop the game before deleting this instance.".into()));
    }
    // A running download would write files back into the deleted folder.
    if state.tasks.running_for(&id) {
        return Err(CmdError("Wait for this instance's downloads to finish before deleting it.".into()));
    }
    let s = state.inner().clone();
    let result = blocking(move || s.instances.delete(&id).map_err(|e| e.to_string())).await;
    let _ = app.emit("instances-changed", ());
    result
}

#[tauri::command]
pub async fn open_instance_folder(app: AppHandle, state: S<'_>, id: String) -> Res<()> {
    let s = state.inner().clone();
    let inst = blocking(move || s.instances.get(&id).map_err(|e| e.to_string())).await?;
    app.opener().open_path(inst.game_dir().display().to_string(), None::<&str>)?;
    Ok(())
}

#[tauri::command]
pub fn open_data_folder(app: AppHandle, state: S<'_>) -> Res<()> {
    app.opener().open_path(state.layout.root().display().to_string(), None::<&str>)?;
    Ok(())
}

/// Copy an image into an instance (or server) folder as its icon.
pub(crate) fn copy_icon(manager: &launcher_instance::InstanceManager, id: &str, path: &std::path::Path) -> Result<(), String> {
    let meta = std::fs::metadata(path).map_err(|e| e.to_string())?;
    if meta.len() > 4 * 1024 * 1024 {
        return Err("Icon images must be smaller than 4 MB.".into());
    }
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    if !matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp" | "gif") {
        return Err("Choose a PNG, JPEG, WebP or GIF image.".into());
    }
    let inst = manager.get(id).map_err(|e| e.to_string())?;
    // Read first: the picture may be the current icon itself.
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    for old in ["png", "jpg", "jpeg", "webp", "gif"] {
        let _ = std::fs::remove_file(inst.dir.join(format!("icon.{old}")));
    }
    std::fs::write(inst.dir.join(format!("icon.{ext}")), bytes).map_err(|e| e.to_string())?;
    manager.update(id, |c| c.icon = Some(format!("custom:{ext}"))).map_err(|e| e.to_string())?;
    Ok(())
}

/// Give an instance its own picture as icon.
#[tauri::command]
pub async fn set_instance_icon(app: AppHandle, state: S<'_>, id: String, path: PathBuf) -> Res<()> {
    let s = state.inner().clone();
    blocking(move || copy_icon(&s.instances, &id, &path)).await?;
    let _ = app.emit("instances-changed", ());
    Ok(())
}

/// Custom icon as a data URL (built-in icons are drawn by the UI).
#[tauri::command]
pub async fn instance_icon(state: S<'_>, id: String) -> Res<Option<String>> {
    let s = state.inner().clone();
    blocking(move || {
        let inst = s.instances.get(&id).or_else(|e| s.servers.get(&id).map_err(|_| e)).map_err(|e| e.to_string())?;
        let Some(ext) = inst.config.icon.as_deref().and_then(|i| i.strip_prefix("custom:")) else {
            return Ok(None);
        };
        let mime = match ext {
            "jpg" | "jpeg" => "image/jpeg",
            "webp" => "image/webp",
            "gif" => "image/gif",
            _ => "image/png",
        };
        let bytes = std::fs::read(inst.dir.join(format!("icon.{ext}"))).map_err(|e| e.to_string())?;
        Ok(Some(format!("data:{mime};base64,{}", base64::engine::general_purpose::STANDARD.encode(bytes))))
    })
    .await
}

// ---- versions -------------------------------------------------------------

#[derive(Serialize)]
pub struct VersionView {
    id: String,
    kind: &'static str,
    release_time: String,
}

#[tauri::command]
pub async fn list_versions(state: S<'_>, snapshots: bool) -> Res<Vec<VersionView>> {
    let m = state.manifest().await?;
    Ok(m.versions
        .into_iter()
        .filter(|v| snapshots || v.kind == VersionKind::Release)
        .map(|v| VersionView {
            kind: match v.kind {
                VersionKind::Release => "release",
                VersionKind::Snapshot => "snapshot",
                VersionKind::OldBeta => "beta",
                VersionKind::OldAlpha => "alpha",
                VersionKind::Other => "other",
            },
            release_time: v.release_time.chars().take(10).collect(),
            id: v.id,
        })
        .collect())
}

// ---- play -----------------------------------------------------------------

#[tauri::command]
pub async fn launch_instance(app: AppHandle, state: S<'_>, id: String, launch_as: Option<LaunchAs>, join: Option<(String, u16)>) -> Res<()> {
    let (app2, s) = (app.clone(), state.inner().clone());
    // Runs until the game exits; progress and errors arrive as events.
    tauri::async_runtime::spawn(async move {
        if let Err(e) = game::launch(app2, s, id.clone(), launch_as.unwrap_or_default(), join).await {
            tracing::warn!(instance = %id, error = %e, "launch failed");
        }
    });
    Ok(())
}

#[tauri::command]
pub fn stop_instance(state: S<'_>, id: String) -> bool {
    game::stop(&state, &id)
}

#[tauri::command]
pub fn running_instances(state: S<'_>) -> Vec<String> {
    state.running.lock().unwrap().keys().cloned().collect()
}

#[tauri::command]
pub fn game_log(state: S<'_>, id: String) -> Vec<LogView> {
    state
        .logs
        .lock()
        .unwrap()
        .get(&id)
        .map(|b| b.iter().map(LogView::from).collect())
        .unwrap_or_default()
}

#[tauri::command]
pub async fn repair_instance(app: AppHandle, state: S<'_>, id: String) -> Res<()> {
    let s = state.inner().clone();
    let inst = {
        let id = id.clone();
        blocking(move || s.instances.get(&id).map_err(|e| e.to_string())).await?
    };
    game::prepare_instance(&app, &state, &inst, true).await?;
    Ok(())
}

// ---- downloads ------------------------------------------------------------

#[tauri::command]
pub fn tasks_snapshot(state: S<'_>) -> Vec<TaskView> {
    state.tasks.snapshot()
}

#[tauri::command]
pub fn clear_finished_tasks(state: S<'_>) {
    state.tasks.clear_finished()
}

// ---- accounts -------------------------------------------------------------

#[derive(Serialize)]
pub struct AccountsView {
    accounts: Vec<launcher_auth::Account>,
    default_id: Option<String>,
    offline_allowed: bool,
}

#[tauri::command]
pub async fn accounts_list(state: S<'_>) -> Res<AccountsView> {
    let s = state.inner().clone();
    blocking(move || {
        let e = |e: launcher_auth::AuthError| e.to_string();
        Ok(AccountsView {
            accounts: s.accounts.list().map_err(e)?,
            default_id: s.accounts.default_account().map_err(e)?.map(|a| a.id),
            offline_allowed: game::dev_offline() || s.accounts.offline_allowed().map_err(e)?,
        })
    })
    .await
}

#[derive(Clone, Serialize)]
pub struct DeviceCodeView {
    user_code: String,
    verification_uri: String,
    message: String,
    expires_in: u64,
}

#[derive(Clone, Serialize)]
#[serde(tag = "result", rename_all = "lowercase")]
enum LoginEvent {
    Success { name: String },
    Error { message: String },
}

/// Starts sign-in and returns the code to show; completion arrives as an
/// "account-login" event.
#[tauri::command]
pub async fn account_login_start(app: AppHandle, state: S<'_>) -> Res<DeviceCodeView> {
    let client_id = launcher_auth::client_id_or_default(&std::env::var("LAUNCHER_MSA_CLIENT_ID").unwrap_or_default()).to_string();
    // The code (or the error that prevented getting one) comes back on `tx`;
    // the final result arrives later as an "account-login" event.
    let (tx, rx) = tokio::sync::oneshot::channel::<Result<DeviceCodeView, String>>();
    let tx = Arc::new(std::sync::Mutex::new(Some(tx)));
    let accounts = state.accounts.clone();
    let app2 = app.clone();
    tauri::async_runtime::spawn(async move {
        let tx2 = tx.clone();
        let result = accounts
            .add_with_device_code(&client_id, move |c| {
                if let Some(tx) = tx2.lock().unwrap().take() {
                    let _ = tx.send(Ok(DeviceCodeView {
                        user_code: c.user_code.clone(),
                        verification_uri: c.verification_uri.clone(),
                        message: c.message.clone(),
                        expires_in: c.expires_in,
                    }));
                }
            })
            .await;
        match (result, tx.lock().unwrap().take()) {
            // Failed before a code was shown: report through the command's result.
            (Err(e), Some(tx)) => {
                let _ = tx.send(Err(e.to_string()));
            }
            (Err(e), None) => {
                let _ = app2.emit("account-login", LoginEvent::Error { message: e.to_string() });
            }
            (Ok(a), _) => {
                let _ = app2.emit("accounts-changed", ());
                let _ = app2.emit("account-login", LoginEvent::Success { name: a.name });
            }
        }
    });
    match rx.await {
        Ok(Ok(code)) => Ok(code),
        Ok(Err(e)) => Err(CmdError(e)),
        Err(_) => Err(CmdError("Microsoft sign-in stopped unexpectedly.".into())),
    }
}
/// A plain http(s) link, or None. Links come from mod pages, so anything that
/// could start a program or open a file is refused.
fn web_link(url: &str) -> Option<String> {
    let u = reqwest::Url::parse(url).ok()?;
    let plain = matches!(u.scheme(), "http" | "https") && u.has_host() && u.username().is_empty() && u.password().is_none();
    plain.then(|| u.to_string())
}

#[tauri::command]
pub fn open_url(app: AppHandle, url: String) -> Res<()> {
    let url = web_link(&url).ok_or_else(|| CmdError("Only web links can be opened.".into()))?;
    app.opener().open_url(url, None::<&str>)?;
    Ok(())
}

#[tauri::command]
pub async fn account_remove(app: AppHandle, state: S<'_>, id: String) -> Res<()> {
    let s = state.inner().clone();
    blocking(move || s.accounts.remove(&id).map(|_| ()).map_err(|e| e.to_string())).await?;
    let _ = app.emit("accounts-changed", ());
    Ok(())
}

#[tauri::command]
pub async fn account_set_default(app: AppHandle, state: S<'_>, id: String) -> Res<()> {
    let s = state.inner().clone();
    blocking(move || s.accounts.set_default(&id).map_err(|e| e.to_string())).await?;
    let _ = app.emit("accounts-changed", ());
    Ok(())
}

// ---- settings & java --------------------------------------------------------

#[tauri::command]
pub fn get_settings(state: S<'_>) -> Settings {
    state.settings.lock().unwrap().clone()
}

#[tauri::command]
pub fn save_settings(state: S<'_>, settings: Settings) -> Res<Settings> {
    let settings = settings.sanitized();
    settings.save(&state.settings_path)?;
    state.engine.set_speed_limit(settings.speed_limit_kbps as u64 * 1024);
    *state.settings.lock().unwrap() = settings.clone();
    Ok(settings)
}

// ---- background -------------------------------------------------------------

/// Formats the webview plays natively. Videos loop muted.
const BACKGROUND_EXTS: &[&str] = &["mp4", "webm", "gif", "png", "jpg", "jpeg", "webp"];
const BACKGROUND_MAX_BYTES: u64 = 512 * 1024 * 1024;

fn backgrounds_dir(state: &AppState) -> PathBuf {
    state.layout.root().join("backgrounds")
}

/// Deletes every imported background except `keep`.
fn prune_backgrounds(dir: &std::path::Path, keep: Option<&str>) {
    if let Ok(entries) = std::fs::read_dir(dir) {
        for e in entries.flatten() {
            if keep != e.file_name().to_str() {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
}

/// Copies a video, GIF or image into the data folder and makes it the
/// background. The copy means the original can be moved or deleted.
#[tauri::command]
pub async fn set_background(state: S<'_>, path: PathBuf) -> Res<Settings> {
    let s = state.inner().clone();
    blocking(move || {
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .filter(|e| BACKGROUND_EXTS.contains(&e.as_str()))
            .ok_or("Choose an MP4, WebM, GIF, PNG, JPEG or WebP file")?;
        let meta = std::fs::metadata(&path).map_err(|e| format!("Can't read {}: {e}", path.display()))?;
        if meta.len() > BACKGROUND_MAX_BYTES {
            return Err(format!("File is {} MB; the limit is 512 MB", meta.len() / (1024 * 1024)));
        }
        let dir = backgrounds_dir(&s);
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        // A new name each time so the webview never shows a cached old file.
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis();
        let name = format!("background-{stamp}.{ext}");
        let tmp = dir.join(format!("{name}.part"));
        std::fs::copy(&path, &tmp).map_err(|e| format!("Copy failed: {e}"))?;
        std::fs::rename(&tmp, dir.join(&name)).map_err(|e| e.to_string())?;
        let mut settings = s.settings.lock().unwrap().clone();
        settings.background = name.clone();
        settings.save(&s.settings_path).map_err(|e| e.to_string())?;
        *s.settings.lock().unwrap() = settings.clone();
        prune_backgrounds(&dir, Some(&name));
        Ok(settings)
    })
    .await
}

#[tauri::command]
pub async fn clear_background(state: S<'_>) -> Res<Settings> {
    let s = state.inner().clone();
    blocking(move || {
        let mut settings = s.settings.lock().unwrap().clone();
        settings.background.clear();
        settings.save(&s.settings_path).map_err(|e| e.to_string())?;
        *s.settings.lock().unwrap() = settings.clone();
        prune_backgrounds(&backgrounds_dir(&s), None);
        Ok(settings)
    })
    .await
}

/// Absolute path of the current background, allowed on the asset protocol
/// (only this one file is), or None when there is none or it went missing.
#[tauri::command]
pub fn background_src(app: AppHandle, state: S<'_>) -> Res<Option<String>> {
    let name = state.settings.lock().unwrap().background.clone();
    if name.is_empty() {
        return Ok(None);
    }
    let path = backgrounds_dir(&state).join(&name);
    if !path.is_file() {
        return Ok(None);
    }
    app.asset_protocol_scope().allow_file(&path)?;
    Ok(Some(path.to_string_lossy().into_owned()))
}

#[derive(Serialize)]
pub struct JavaView {
    path: String,
    version: String,
    major: u32,
    arch: String,
    vendor: String,
    managed: bool,
}

#[tauri::command]
pub async fn java_list(state: S<'_>) -> Res<Vec<JavaView>> {
    let runtimes = state.layout.runtimes();
    let found = launcher_java::discover(std::slice::from_ref(&runtimes)).await;
    Ok(found
        .into_iter()
        .map(|j| JavaView {
            managed: j.path.starts_with(&runtimes),
            path: j.path.display().to_string(),
            version: j.version,
            major: j.major,
            arch: j.arch,
            vendor: j.vendor,
        })
        .collect())
}

/// Java versions that can be downloaded, newest first.
#[tauri::command]
pub async fn java_releases(state: S<'_>) -> Res<Vec<launcher_java::JavaRelease>> {
    Ok(launcher_java::Temurin::new(state.engine.clone(), state.layout.runtimes()).releases().await?)
}

/// Download a Java version (shown as a task). Returns its executable.
#[tauri::command]
pub async fn java_install(app: AppHandle, state: S<'_>, major: u32) -> Res<String> {
    let title = format!("Java {major}");
    if state.moving.load(std::sync::atomic::Ordering::SeqCst) {
        return Err("The data folder is being moved. Wait until that's done.".into());
    }
    if state.tasks.running_titled(&title) {
        return Err(CmdError(format!("Java {major} is already being installed.")));
    }
    let (task, progress) = state.tasks.start(title, None);
    let _ = app.emit("tasks-changed", ());
    let r = launcher_java::Temurin::new(state.engine.clone(), state.layout.runtimes())
        .install(major, progress)
        .await
        .map_err(|e| e.to_string());
    state.tasks.finish(task, r.as_ref().map(|_| ()).map_err(Clone::clone));
    let _ = app.emit("tasks-changed", ());
    Ok(r?.path.display().to_string())
}

/// Remove a Java that Cinder downloaded, unless something is set to use it.
#[tauri::command]
pub async fn java_remove(state: S<'_>, path: PathBuf) -> Res<()> {
    let s = state.inner().clone();
    let root = s.layout.runtimes();
    if !s.running.lock().unwrap().is_empty() || crate::servers::any_running(&s) || s.tasks.any_running() {
        return Err("Close running games and servers and wait for downloads to finish first.".into());
    }
    if std::path::Path::new(&s.settings.lock().unwrap().java_path) == path {
        return Err("This is the Java for all instances. Choose another one, or Automatic, first.".into());
    }
    blocking(move || {
        let mut users = Vec::new();
        for m in [&s.instances, &s.servers] {
            for i in m.list(&ListQuery::default()).map_err(|e| e.to_string())? {
                let inst = m.get(&i.id).map_err(|e| e.to_string())?;
                if inst.config.java.path.as_deref() == Some(path.as_path()) {
                    users.push(inst.config.name);
                }
            }
        }
        if !users.is_empty() {
            return Err(format!("Used by {}. Choose another Java in its settings first.", users.join(", ")));
        }
        launcher_java::uninstall(&root, &path).map_err(|e| e.to_string())
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::web_link;

    #[test]
    fn only_web_links_open() {
        for ok in ["https://www.curseforge.com/minecraft/mc-mods/jei", "https://microsoft.com/link", "http://example.com/a?b=c"] {
            assert!(web_link(ok).is_some(), "{ok}");
        }
        for bad in ["file:///C:/Windows/System32/calc.exe", "C:\\Windows\\calc.exe", "ms-settings:", "javascript:alert(1)", "https://user:pw@example.com/", "calc.exe", ""] {
            assert!(web_link(bad).is_none(), "{bad}");
        }
    }
}
