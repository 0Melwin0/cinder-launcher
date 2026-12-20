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
struct LogEvent<'a> {
    id: &'a str,
    lines: Vec<LogView>,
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

fn now() -> u64 {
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
        let engine = launcher_download::Engine::with_client(
            state.engine.client().clone(),
            launcher_download::EngineConfig {
                verify_existing: launcher_download::VerifyExisting::Hash,
                ..state.engine.config().clone()
            },
        );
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

    let (component, required) = vanilla
        .version
        .java_version
        .as_ref()
        .map(|j| (j.component.clone(), j.major_version))
        .unwrap_or_else(|| ("jre-legacy".into(), 8));
    let java = match &inst.config.java.path {
        Some(p) => p.clone(),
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
            inst.config.game_version, info.version
        ));
    }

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

pub async fn launch(app: AppHandle, state: Arc<AppState>, id: String, launch_as: LaunchAs) -> Result<(), String> {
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

    let result = run(&app, &state, &id, &inst, launch_as).await;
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
) -> Result<(), String> {
    // Identity first: a sign-in problem should not wait for downloads.
    let session = resolve_session(state, launch_as).await?;
    let (installed, java) = prepare_instance(app, state, inst, false).await?;

    let default_mem = state.settings.lock().unwrap().default_max_memory_mb;
    let opts = LaunchOptions {
        game_dir: inst.game_dir(),
        java,
        min_memory_mb: inst.config.java.min_memory_mb,
        max_memory_mb: Some(inst.config.java.max_memory_mb.unwrap_or(default_mem)),
        extra_jvm_args: inst.config.java.jvm_args.clone(),
        resolution: inst.config.resolution,
        session,
        launcher_name: "launcher".into(),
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

pub fn stop(state: &AppState, id: &str) -> bool {
    match state.running.lock().unwrap().get_mut(id).and_then(|r| r.stop.take()) {
        Some(tx) => tx.send(()).is_ok(),
        None => false,
    }
}
