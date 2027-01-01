//! Updating Cinder itself from its GitHub releases (ADR-20).
//!
//! `latest.json` on the newest release names the version and its signed installer. The plugin
//! refuses anything not signed with Cinder's key, or signed for another version than announced.

use crate::state::AppState;
use serde::Serialize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Emitter, State};
use tauri_plugin_updater::{Error, Update, UpdaterExt};

type Res<T> = Result<T, String>;

/// A found update, and its verified installer once that's downloaded.
#[derive(Default)]
pub struct Updates {
    found: Mutex<Option<Update>>,
    ready: Mutex<Option<(String, Vec<u8>)>>,
    busy: AtomicBool,
}

#[derive(Serialize)]
pub struct UpdateInfo {
    version: String,
    notes: String,
}

#[derive(Clone, Serialize)]
struct UpdateProgress {
    bytes: u64,
    total: Option<u64>,
}

/// Only an installed Cinder can update itself: the installer wouldn't touch a copy built from
/// source, it would put a second one next to it.
fn installed() -> bool {
    tauri::utils::platform::bundle_type().is_some()
}

#[tauri::command]
pub fn update_supported() -> bool {
    installed()
}

/// Look for a newer release. `None`: this is the newest.
#[tauri::command]
pub async fn update_check(app: AppHandle, updates: State<'_, Updates>) -> Res<Option<UpdateInfo>> {
    if !installed() {
        return Err("This copy of Cinder was built from source, so it doesn't update itself.".into());
    }
    let updater = app.updater_builder().timeout(Duration::from_secs(20)).build().map_err(|e| e.to_string())?;
    let mut found = updater.check().await.map_err(|e| {
        tracing::warn!(error = %e, "update check failed");
        explain(&e)
    })?;
    if let Some(u) = found.as_mut() {
        // That limit was for the small file; the installer may take a while.
        u.timeout = None;
    }
    let info = found.as_ref().map(|u| UpdateInfo { version: u.version.clone(), notes: u.body.clone().unwrap_or_default() });
    *updates.found.lock().unwrap() = found;
    Ok(info)
}

/// Download the update found last, then start its installer. That closes Cinder and opens the new
/// version, so this only returns when something is in the way.
#[tauri::command]
pub async fn update_install(app: AppHandle, state: State<'_, Arc<AppState>>, updates: State<'_, Updates>) -> Res<()> {
    let update = updates.found.lock().unwrap().clone().ok_or("Check for updates first.")?;
    if let Some(why) = in_the_way(&state) {
        return Err(why.into());
    }
    if updates.busy.swap(true, Ordering::SeqCst) {
        return Err("The update is already being downloaded.".into());
    }
    let result = run(&app, &state, &updates, &update).await;
    updates.busy.store(false, Ordering::SeqCst);
    result
}

async fn run(app: &AppHandle, state: &AppState, updates: &Updates, update: &Update) -> Res<()> {
    let have = updates.ready.lock().unwrap().take().filter(|(v, _)| *v == update.version);
    let bytes = match have {
        Some((_, b)) => b,
        None => {
            let (mut got, mut shown) = (0u64, 0u64);
            update
                .download(
                    |n, total| {
                        got += n as u64;
                        if got - shown >= 64 * 1024 || Some(got) == total {
                            shown = got;
                            let _ = app.emit("update-progress", UpdateProgress { bytes: got, total });
                        }
                    },
                    || {},
                )
                .await
                .map_err(|e| {
                    tracing::warn!(error = %e, "update download failed");
                    explain(&e)
                })?
        }
    };
    // A game or server may have been started while it downloaded.
    if let Some(why) = in_the_way(state) {
        *updates.ready.lock().unwrap() = Some((update.version.clone(), bytes));
        return Err(why.into());
    }
    tracing::info!(version = %update.version, "installing update");
    update.install(&bytes).map_err(|e| {
        tracing::warn!(error = %e, "update install failed");
        format!("The installer couldn't be started: {e}")
    })
}

/// What the restart would interrupt.
fn in_the_way(state: &AppState) -> Option<&'static str> {
    if !state.running.lock().unwrap().is_empty() {
        Some("Close the running game first, then update.")
    } else if crate::servers::any_running(state) {
        Some("Stop the running server first, then update.")
    } else if state.tasks.any_running() {
        Some("Wait for the downloads to finish, then update.")
    } else if state.moving.load(Ordering::SeqCst) {
        Some("Wait until the data folder has been moved, then update.")
    } else {
        None
    }
}

fn explain(e: &Error) -> String {
    match e {
        Error::Minisign(_) | Error::Base64(_) | Error::SignatureUtf8(_) | Error::SignedVersionMismatch { .. } | Error::MissingSignedVersion => {
            "This update isn't signed by Cinder's developer, so it wasn't installed.".into()
        }
        Error::Reqwest(_) | Error::Network(_) => "Couldn't reach GitHub. Check your internet connection and try again.".into(),
        Error::ReleaseNotFound => "GitHub has no update information right now. Try again later.".into(),
        Error::TargetNotFound(_) | Error::TargetsNotFound(_) => "The newest version has no installer for this computer.".into(),
        other => format!("The update failed: {other}"),
    }
}
