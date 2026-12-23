//! Install and launch flow for one instance, reported to the UI via events.

use crate::state::{AppState, RunningGame};
use launcher_instance::Loader;
use launcher_loaders::LoaderKind;
use launcher_java::{probe, RuntimeManager};
use launcher_launch::{LaunchOptions, LogLine, Session, UserType};
use launcher_mc::Installed;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter};

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "state", rename_all = "lowercase")]
pub enum GameState {
    Preparing,
    Running { pid: Option<u32> },
    Exited { code: Option<i32>, crashed: bool, log_path: Option<String> },
    Failed { error: String },
}

#[derive(Clone, Serialize)]
struct StateEvent<'a> {
    id: &'a str,
    #[serde(flatten)]
    state: GameState,
}

#[derive(Clone, Serialize)]
pub struct LogEvent<'a> {
    pub id: &'a str,
    pub lines: Vec<LogView>,
}

#[derive(Clone, Serialize)]
pub struct LogView {
    pub level: &'static str,
    pub text: String,
}

impl From<&LogLine> for LogView {
    fn from(l: &LogLine) -> Self {
        use launcher_launch::Level::*;
        Self {
            level: match l.level {
                Trace | Debug => "debug",
                Info => "info",
                Warn => "warn",
                Error | Fatal => "error",
                Unknown => "plain",
            },
            text: l.text.clone(),
        }
    }
}

/// Who to play as.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LaunchAs {
    #[default]
    Default,
    Account(String),
    Offline(String),
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

pub fn emit_state(app: &AppHandle, id: &str, state: GameState) {
    let _ = app.emit("game-state", StateEvent { id, state });
}

/// Development builds may play offline without an account (set LAUNCHER_DEV_OFFLINE=1).
/// Release builds always require an account that owns the game first.
pub fn dev_offline() -> bool {
    cfg!(debug_assertions) && std::env::var_os("LAUNCHER_DEV_OFFLINE").is_some()
}

pub async fn resolve_session(state: &AppState, launch_as: LaunchAs) -> Result<Session, String> {
    let offline_ok = || -> Result<(), String> {
        if dev_offline() || state.accounts.offline_allowed().map_err(|e| e.to_string())? {
            Ok(())
        } else {
            Err("Offline play becomes available after you add a Microsoft account that owns Minecraft.".into())
        }
    };
    let account_id = match launch_as {
        LaunchAs::Offline(name) => {
            offline_ok()?;
            return Session::offline(&name).map_err(|e| e.to_string());
        }
        LaunchAs::Account(id) => id,
        LaunchAs::Default => match state.accounts.default_account().map_err(|e| e.to_string())? {
            Some(a) => a.id,
            None => {
                let name = state.settings.lock().unwrap().offline_name.clone();
                if dev_offline() {
                    return Session::offline(&name).map_err(|e| e.to_string());
                }
                return Err("Add a Microsoft account on the Accounts page to play.".into());
            }
        },
    };
    let s = state.accounts.session(&account_id).await.map_err(|e| e.to_string())?;
    Ok(Session { name: s.name, uuid: s.id, access_token: s.access_token, xuid: None, user_type: UserType::Msa })
}

/// Install (or repair with full hashing when `repair`) the instance's game version as a task.
pub async fn install_version(
    app: &AppHandle,
    state: &AppState,
    instance_id: &str,
    version: &str,
    repair: bool,
) -> Result<Installed, String> {
    let title = if repair { format!("Repairing {version}") } else { format!("Installing {version}") };
    let (task, progress) = state.tasks.start(title, Some(instance_id.to_string()));
    let _ = app.emit("tasks-changed", ());
    let result = if repair {
        let engine = state.engine.with_verify(launcher_download::VerifyExisting::Hash);
        launcher_mc::Installer::new(engine, state.layout.clone(), state.env.clone())
            .install(version, progress)
            .await
    } else {
        state.installer.install(version, progress).await
    }
    .map_err(|e| e.to_string());
    state.tasks.finish(task, result.as_ref().map(|_| ()).map_err(Clone::clone));
    let _ = app.emit("tasks-changed", ());
    result
}

/// The loader an instance uses, if any.
pub fn loader_of(loader: &Loader) -> Option<(LoaderKind, &str)> {
    match loader {
        Loader::Vanilla => None,
        Loader::Fabric { version } => Some((LoaderKind::Fabric, version)),
        Loader::Quilt { version } => Some((LoaderKind::Quilt, version)),
        Loader::Forge { version } => Some((LoaderKind::Forge, version)),
        Loader::NeoForge { version } => Some((LoaderKind::NeoForge, version)),
    }
}

/// The Java to run a version with, downloaded if needed (shown as a task).
pub async fn pick_java(
    app: &AppHandle,
    state: &AppState,
    id: &str,
    own: &launcher_instance::JavaSettings,
    game_version: &str,
    wanted: Option<&launcher_mc::version::JavaVersion>,
) -> Result<std::path::PathBuf, String> {
    let (component, required) = wanted
        .map(|j| (j.component.clone(), j.major_version))
        .unwrap_or_else(|| ("jre-legacy".into(), 8));
    // Instance Java, else the global Java if it is new enough, else the
    // runtime Mojang recommends for this version.
    let global_java = {
        let g = state.settings.lock().unwrap().java_path.clone();
        (!g.is_empty()).then(|| std::path::PathBuf::from(g))
    };
    let global_java = match global_java {
        Some(g) if own.path.is_none() => match probe(&g).await {
            Ok(info) if info.major >= required => Some(g),
            Ok(info) => {
                tracing::info!(java = %g.display(), have = info.major, required, "global Java too old for this version, using the managed runtime");
                None
            }
            Err(e) => return Err(format!("The Java set in Settings can't be used ({}): {e}", g.display())),
        },
        _ => None,
    };
    let java = match own.path.clone().or(global_java) {
        Some(p) => p,
        None => {
            let (task, progress) = state.tasks.start(format!("Java runtime {component}"), Some(id.to_string()));
            let _ = app.emit("tasks-changed", ());
            let rm = RuntimeManager::new(state.engine.clone(), state.layout.runtimes(), state.layout.meta());
            let r = rm.ensure(&component, progress).await.map_err(|e| e.to_string());
            state.tasks.finish(task, r.as_ref().map(|_| ()).map_err(Clone::clone));
            let _ = app.emit("tasks-changed", ());
            r?.java
        }
    };
    let info = probe(&java).await.map_err(|e| e.to_string())?;
    if info.major < required {
        return Err(format!(
            "Minecraft {} needs Java {required} or newer; the selected Java is {}.",
            game_version, info.version
        ));
    }
    Ok(java)
}

/// Everything an instance needs before it can start: the game version, a
/// Java that can run it, and its mod loader. Each step shows as a task.
/// With `repair`, files are hashed and the loader installer runs again.
pub async fn prepare_instance(
    app: &AppHandle,
    state: &AppState,
    inst: &launcher_instance::Instance,
    repair: bool,
) -> Result<(Installed, std::path::PathBuf), String> {
    let id = inst.config.id.as_str();
    let vanilla = install_version(app, state, id, &inst.config.game_version, repair).await?;

    let c = &inst.config;
    let java = pick_java(app, state, id, &c.java, &c.game_version, vanilla.version.java_version.as_ref()).await?;

    let Some((kind, version)) = loader_of(&inst.config.loader) else {
        return Ok((vanilla, java));
    };
    let (task, progress) = state.tasks.start(format!("{} {version}", kind.name()), Some(id.to_string()));
    let _ = app.emit("tasks-changed", ());
    let result = state
        .loaders
        .install(
            &launcher_loaders::LoaderRequest { kind, game: inst.config.game_version.clone(), version: version.to_string() },
            &vanilla,
            &java,
            repair,
            progress,
        )
        .await
        .map_err(|e| e.to_string());
    state.tasks.finish(task, result.as_ref().map(|_| ()).map_err(Clone::clone));
    let _ = app.emit("tasks-changed", ());
    Ok((result?, java))
}

pub async fn launch(app: AppHandle, state: Arc<AppState>, id: String, launch_as: LaunchAs, join: Option<(String, u16)>) -> Result<(), String> {
    if state.moving.load(std::sync::atomic::Ordering::SeqCst) {
        return Err("The data folder is being moved. Wait until that's done.".into());
    }
    if state.running.lock().unwrap().contains_key(&id) {
        return Err("This instance is already running.".into());
    }
    let inst = {
        let s = state.clone();
        let id = id.clone();
        tokio::task::spawn_blocking(move || s.instances.get(&id)).await.map_err(|e| e.to_string())?
    }
    .map_err(|e| e.to_string())?;
    state.running.lock().unwrap().insert(id.clone(), RunningGame { started_at: now(), stop: None });
    emit_state(&app, &id, GameState::Preparing);

    let result = run(&app, &state, &id, &inst, launch_as, join).await;
    state.running.lock().unwrap().remove(&id);
    if let Err(e) = &result {
        emit_state(&app, &id, GameState::Failed { error: e.clone() });
    }
    result
}

async fn run(
    app: &AppHandle,
    state: &Arc<AppState>,
    id: &str,
    inst: &launcher_instance::Instance,
    launch_as: LaunchAs,
    join: Option<(String, u16)>,
) -> Result<(), String> {
    // Identity first: a sign-in problem should not wait for downloads.
    let session = resolve_session(state, launch_as).await?;
    let (installed, java) = prepare_instance(app, state, inst, false).await?;

    let g = state.settings.lock().unwrap().clone();
    let o = &inst.config.launch;
    // Instance values win; an instance's empty string switches a global command off.
    let pick = |own: &Option<String>, global: &str| own.clone().unwrap_or_else(|| global.to_string()).trim().to_string();
    let pre_launch = pick(&o.pre_launch, &g.pre_launch);
    let post_exit = pick(&o.post_exit, &g.post_exit);
    let wrapper = pick(&o.wrapper, &g.wrapper);
    let mut env = launcher_launch::parse_env(&g.env);
    for (k, v) in launcher_launch::parse_env(o.env.as_deref().unwrap_or("")) {
        env.retain(|(ek, _)| *ek != k);
        env.push((k, v));
    }
    let mut jvm_args = launcher_launch::split_command(&g.jvm_args);
    jvm_args.extend(inst.config.java.jvm_args.iter().cloned());
    let hook_env = hook_env(inst, &java);

    if !pre_launch.is_empty() {
        log_line(app, state, id, format!("[Cinder] Running pre-launch command: {pre_launch}"));
        let code = run_hook(app, state, id, &pre_launch, &inst.game_dir(), &hook_env).await?;
        if code != Some(0) {
            return Err(format!("The pre-launch command failed (exit code {}), so the game was not started.", code.map_or("none".into(), |c| c.to_string())));
        }
    }

    let opts = LaunchOptions {
        game_dir: inst.game_dir(),
        java,
        min_memory_mb: inst.config.java.min_memory_mb.or((g.default_min_memory_mb > 0).then_some(g.default_min_memory_mb)),
        max_memory_mb: Some(inst.config.java.max_memory_mb.unwrap_or(g.default_max_memory_mb)),
        extra_jvm_args: jvm_args,
        resolution: inst.config.resolution.or((g.game_width > 0).then_some((g.game_width, g.game_height))),
        fullscreen: o.fullscreen.unwrap_or(g.fullscreen),
        wrapper: launcher_launch::split_command(&wrapper),
        env,
        session,
        join,
        launcher_name: "cinder-launcher".into(),
        launcher_version: env!("CARGO_PKG_VERSION").into(),
    };
    let cmd = launcher_launch::prepare(&state.layout, &state.env, &installed, &opts)
        .await
        .map_err(|e| e.to_string())?;

    let log_path = inst.game_dir().join("logs").join(format!("launcher-{}.log", now()));
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<LogLine>();
    let game = cmd.spawn(&log_path, Some(tx)).map_err(|e| e.to_string())?;
    state.logs.lock().unwrap().remove(id);
    let started_at = now();
    let (stop_tx, stop_rx) = tokio::sync::oneshot::channel();
    if let Some(r) = state.running.lock().unwrap().get_mut(id) {
        r.started_at = started_at;
        r.stop = Some(stop_tx);
    }
    emit_state(app, id, GameState::Running { pid: game.pid });
    window_while_playing(app, &g.on_launch, true);

    // Forward logs in batches every 100 ms (never one event per line).
    let forward = {
        let app = app.clone();
        let state = state.clone();
        let id = id.to_string();
        tokio::spawn(async move {
            let mut batch: Vec<LogLine> = Vec::new();
            let mut tick = tokio::time::interval(Duration::from_millis(100));
            loop {
                tokio::select! {
                    line = rx.recv() => match line {
                        Some(l) => batch.push(l),
                        None => break,
                    },
                    _ = tick.tick() => {
                        if !batch.is_empty() {
                            state.push_logs(&id, &batch);
                            let lines = batch.iter().map(LogView::from).collect();
                            let _ = app.emit("game-log", LogEvent { id: &id, lines });
                            batch.clear();
                        }
                    }
                }
            }
            if !batch.is_empty() {
                state.push_logs(&id, &batch);
                let lines = batch.iter().map(LogView::from).collect();
                let _ = app.emit("game-log", LogEvent { id: &id, lines });
            }
        })
    };

    let status = game.wait_or_stop(stop_rx).await.map_err(|e| e.to_string());
    let _ = forward.await;
    let seconds = now().saturating_sub(started_at);
    {
        let s = state.clone();
        let id = id.to_string();
        let _ = tokio::task::spawn_blocking(move || s.instances.record_play(&id, started_at, seconds)).await;
    }
    let _ = app.emit("instances-changed", ());
    window_while_playing(app, &g.on_launch, false);
    if !post_exit.is_empty() {
        log_line(app, state, id, format!("[Cinder] Running post-exit command: {post_exit}"));
        if let Err(e) = run_hook(app, state, id, &post_exit, &inst.game_dir(), &hook_env).await {
            log_line(app, state, id, format!("[Cinder] Post-exit command failed: {e}"));
        }
    }
    let status = status?;
    // `stop()` takes the sender, so a missing sender means the user pressed Stop:
    // a non-zero exit then is not a crash.
    let user_stopped = state.running.lock().unwrap().get(id).is_some_and(|r| r.stop.is_none());
    let crashed = !status.success() && !user_stopped;
    emit_state(
        app,
        id,
        GameState::Exited {
            code: status.code(),
            crashed,
            log_path: Some(log_path.display().to_string()),
        },
    );
    Ok(())
}

/// Variables available to pre-launch and post-exit commands (Prism uses the
/// same names, so existing scripts keep working).
fn hook_env(inst: &launcher_instance::Instance, java: &std::path::Path) -> Vec<(String, String)> {
    vec![
        ("INST_ID".into(), inst.config.id.clone()),
        ("INST_NAME".into(), inst.config.name.clone()),
        ("INST_DIR".into(), inst.dir.display().to_string()),
        ("INST_MC_DIR".into(), inst.game_dir().display().to_string()),
        ("INST_MC_VER".into(), inst.config.game_version.clone()),
        ("INST_LOADER".into(), inst.config.loader.kind().to_string()),
        ("INST_JAVA".into(), java.display().to_string()),
    ]
}

fn log_line(app: &AppHandle, state: &AppState, id: &str, text: String) {
    let line = LogLine { level: launcher_launch::Level::Info, text };
    state.push_logs(id, std::slice::from_ref(&line));
    let _ = app.emit("game-log", LogEvent { id, lines: vec![LogView::from(&line)] });
}

/// Run a user command through the system shell, its output going to the
/// instance's log. Returns the exit code.
async fn run_hook(app: &AppHandle, state: &AppState, id: &str, command: &str, cwd: &std::path::Path, env: &[(String, String)]) -> Result<Option<i32>, String> {
    #[cfg(windows)]
    let mut cmd = {
        let mut c = tokio::process::Command::new("cmd");
        // raw_arg keeps the user's quoting exactly as typed.
        c.arg("/D").arg("/S").arg("/C").raw_arg(format!("\"{command}\""));
        c.creation_flags(0x0800_0000);
        c
    };
    #[cfg(not(windows))]
    let mut cmd = {
        let mut c = tokio::process::Command::new("sh");
        c.arg("-c").arg(command);
        c
    };
    std::fs::create_dir_all(cwd).map_err(|e| e.to_string())?;
    let out = cmd
        .current_dir(cwd)
        .envs(env.iter().map(|(k, v)| (k, v)))
        .stdin(std::process::Stdio::null())
        .output()
        .await
        .map_err(|e| format!("couldn't run the command: {e}"))?;
    for text in String::from_utf8_lossy(&out.stdout).lines().chain(String::from_utf8_lossy(&out.stderr).lines()) {
        log_line(app, state, id, text.to_string());
    }
    Ok(out.status.code())
}

/// Minimize or hide the launcher while a game runs, and bring it back after.
fn window_while_playing(app: &AppHandle, mode: &str, started: bool) {
    use tauri::Manager;
    let Some(w) = app.get_webview_window("main") else { return };
    match (mode, started) {
        ("minimize", true) => {
            let _ = w.minimize();
        }
        ("hide", true) => {
            let _ = w.hide();
        }
        ("minimize" | "hide", false) => {
            let _ = w.show();
            let _ = w.unminimize();
            let _ = w.set_focus();
        }
        _ => {}
    }
}

pub fn stop(state: &AppState, id: &str) -> bool {
    match state.running.lock().unwrap().get_mut(id).and_then(|r| r.stop.take()) {
        Some(tx) => tx.send(()).is_ok(),
        None => false,
    }
}
