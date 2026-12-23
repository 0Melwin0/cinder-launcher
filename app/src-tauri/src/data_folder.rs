//! Choosing where the launcher keeps its data (logic in `launcher_mc::location`).

use crate::state::AppState;
use launcher_mc::location::{self, Location, LocationError, MoveProgress, TargetKind};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;
use tauri::{AppHandle, Emitter, State};

type Res<T> = Result<T, String>;
type S<'a> = State<'a, Arc<AppState>>;

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T, LocationError> + Send + 'static) -> Res<T> {
    tokio::task::spawn_blocking(f).await.map_err(|e| e.to_string())?.map_err(|e| e.to_string())
}

pub fn show_error(text: &str) {
    rfd::MessageDialog::new().set_level(rfd::MessageLevel::Error).set_title("Cinder Launcher").set_description(text).show();
}

/// The data folder to start with. If the chosen one is gone, the user decides:
/// an empty library must never appear without explanation.
pub fn locate(default_root: &Path) -> Res<PathBuf> {
    let error = match location::resolve(default_root) {
        Ok(p) => return Ok(p),
        Err(e) => e,
    };
    let answer = rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Warning)
        .set_title("Cinder Launcher")
        .set_description(format!(
            "{error}\n\nStart with the default folder this time? Your instances and accounts won't show up until the other \
             folder is back.\n\nChoose No to close Cinder, reconnect the drive and open it again."
        ))
        .set_buttons(rfd::MessageButtons::YesNo)
        .show();
    if answer != rfd::MessageDialogResult::Yes {
        std::process::exit(0);
    }
    // From here on the default folder can gain new worlds, so if it holds the
    // old copy of a move it is no longer safe to offer for deletion.
    if let Ok(mut l) = Location::read(default_root) {
        if l.previous.take().is_some() {
            l.write(default_root).map_err(|e| e.to_string())?;
        }
    }
    Ok(default_root.to_path_buf())
}

fn default_root(state: &AppState) -> Res<PathBuf> {
    state.default_root.clone().ok_or_else(|| "The data folder is set by the LAUNCHER_DATA_DIR environment variable.".into())
}

#[derive(Serialize)]
pub struct DataFolderStatus {
    path: String,
    default_path: Option<String>,
    is_default: bool,
    /// The copy left by the last move.
    previous: Option<String>,
}

#[tauri::command]
pub fn data_folder_status(state: S<'_>) -> DataFolderStatus {
    let show = |p: &Path| p.display().to_string();
    let default = state.default_root.as_deref();
    DataFolderStatus {
        path: show(state.layout.root()),
        default_path: default.map(show),
        is_default: default.is_none_or(|d| d == state.layout.root()),
        previous: default.and_then(|d| Location::read(d).ok()?.previous).filter(|p| p.is_dir()).map(|p| show(&p)),
    }
}

#[derive(Serialize)]
pub struct DataFolderCheck {
    path: String,
    kind: TargetKind,
    files: u64,
    bytes: u64,
    free: Option<u64>,
}

/// What choosing this folder would do. Changes nothing.
#[tauri::command]
pub async fn data_folder_check(state: S<'_>, path: PathBuf) -> Res<DataFolderCheck> {
    let (default, current) = (default_root(&state)?, state.layout.root().to_path_buf());
    blocking(move || {
        let t = location::check_target(&default, &current, &path)?;
        let (files, bytes) = match t.kind {
            TargetKind::New => location::measure(&current)?,
            TargetKind::Existing => (0, 0),
        };
        Ok(DataFolderCheck { free: location::free_space(&t.path), path: t.path.display().to_string(), kind: t.kind, files, bytes })
    })
    .await
}

#[derive(Clone, Serialize)]
struct MoveEvent {
    bytes: u64,
    total: u64,
    files: u64,
    total_files: u64,
}

/// Move the data (or switch to a folder that already has some), then restart.
/// `kind` is what the user confirmed: if the folder changed since, stop.
#[tauri::command]
pub async fn data_folder_change(app: AppHandle, state: S<'_>, path: PathBuf, existing: bool) -> Res<()> {
    let (default, current) = (default_root(&state)?, state.layout.root().to_path_buf());
    if state.moving.swap(true, Ordering::SeqCst) {
        return Err("The data folder is already being moved.".into());
    }
    let result = if !state.running.lock().unwrap().is_empty() {
        Err("Close the running game first.".to_string())
    } else if crate::servers::any_running(&state) {
        Err("Stop the running server first.".to_string())
    } else if state.tasks.any_running() {
        Err("Wait for the downloads to finish first.".to_string())
    } else {
        change(&app, default, current, path, existing).await
    };
    if let Err(e) = result {
        state.moving.store(false, Ordering::SeqCst);
        return Err(e);
    }
    app.request_restart();
    Ok(())
}

async fn change(app: &AppHandle, default: PathBuf, current: PathBuf, path: PathBuf, existing: bool) -> Res<()> {
    let progress = Arc::new(MoveProgress::default());
    let (app, p) = (app.clone(), progress.clone());
    let reporter = tokio::spawn(async move {
        loop {
            let get = |a: &std::sync::atomic::AtomicU64| a.load(Ordering::Relaxed);
            let e = MoveEvent { bytes: get(&p.bytes), total: get(&p.total_bytes), files: get(&p.files), total_files: get(&p.total_files) };
            let _ = app.emit("data-move", e);
            tokio::time::sleep(Duration::from_millis(150)).await;
        }
    });
    let result = blocking(move || {
        let t = location::check_target(&default, &current, &path)?;
        if t.path != path || (t.kind == TargetKind::Existing) != existing {
            return Err(LocationError::Refused("That folder has changed since you chose it. Choose it again.".into()));
        }
        match t.kind {
            TargetKind::New => location::move_data(&default, &current, &t.path, &progress),
            // The current data isn't a copy, so it's not offered for deletion.
            TargetKind::Existing => Location::switch(&default, &t.path, None),
        }
    })
    .await;
    reporter.abort();
    result
}

#[tauri::command]
pub async fn data_folder_delete_old(state: S<'_>) -> Res<()> {
    let (default, current) = (default_root(&state)?, state.layout.root().to_path_buf());
    blocking(move || location::delete_previous(&default, &current)).await
}
