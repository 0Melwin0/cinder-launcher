//! What's inside an instance (worlds and backups, screenshots, servers) and
//! the skins and capes of signed-in accounts.

use crate::content::instance;
use crate::state::AppState;
use launcher_auth::{SkinVariant, Wardrobe};
use launcher_saves::{Backup, Screenshot, Server, ServerStatus, World};
use std::path::PathBuf;
use std::sync::Arc;
use tauri::{AppHandle, Manager, State};
use tauri_plugin_opener::OpenerExt;

type Res<T> = Result<T, String>;
type S<'a> = State<'a, Arc<AppState>>;

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Res<T> + Send + 'static) -> Res<T> {
    tokio::task::spawn_blocking(f).await.map_err(|e| e.to_string())?
}

fn trash(state: &AppState) -> PathBuf {
    state.layout.root().join("trash")
}

fn not_running(state: &AppState, id: &str, what: &str) -> Res<()> {
    if state.running.lock().unwrap().contains_key(id) {
        Err(format!("Close the game before you {what}."))
    } else {
        Ok(())
    }
}

// ---- worlds ---------------------------------------------------------------

#[tauri::command]
pub async fn worlds_list(app: AppHandle, state: S<'_>, instance_id: String) -> Res<Vec<World>> {
    let inst = instance(&state, &instance_id).await?;
    let saves = inst.game_dir().join("saves");
    // World icons are shown straight from disk.
    if saves.is_dir() {
        app.asset_protocol_scope().allow_directory(&saves, true).map_err(|e| e.to_string())?;
    }
    let game = inst.game_dir();
    blocking(move || Ok(launcher_saves::list_worlds(&game))).await
}

#[tauri::command]
pub async fn world_backup(state: S<'_>, instance_id: String, world: String) -> Res<Backup> {
    let inst = instance(&state, &instance_id).await?;
    blocking(move || launcher_saves::backup_world(&inst.game_dir(), &world, &inst.dir.join("backups")).map_err(|e| e.to_string())).await
}

#[tauri::command]
pub async fn world_backups(state: S<'_>, instance_id: String, world: Option<String>) -> Res<Vec<Backup>> {
    let inst = instance(&state, &instance_id).await?;
    blocking(move || Ok(launcher_saves::list_backups(&inst.dir.join("backups"), world.as_deref()))).await
}

/// Replace a world with a backup (the current world is backed up first).
#[tauri::command]
pub async fn world_restore(state: S<'_>, instance_id: String, world: String, file: String) -> Res<Option<Backup>> {
    not_running(&state, &instance_id, "restore a world")?;
    let inst = instance(&state, &instance_id).await?;
    blocking(move || launcher_saves::restore_backup(&inst.game_dir(), &inst.dir.join("backups"), &world, &file).map_err(|e| e.to_string())).await
}

#[tauri::command]
pub async fn world_backup_delete(state: S<'_>, instance_id: String, world: String, file: String) -> Res<()> {
    let inst = instance(&state, &instance_id).await?;
    blocking(move || launcher_saves::delete_backup(&inst.dir.join("backups"), &world, &file).map_err(|e| e.to_string())).await
}

/// Move a world to the launcher's trash folder.
#[tauri::command]
pub async fn world_delete(state: S<'_>, instance_id: String, world: String) -> Res<String> {
    not_running(&state, &instance_id, "delete a world")?;
    let inst = instance(&state, &instance_id).await?;
    let t = trash(&state);
    blocking(move || launcher_saves::trash_world(&inst.game_dir(), &world, &t).map(|p| p.display().to_string()).map_err(|e| e.to_string())).await
}

/// Open the saves folder, one world's folder, or the backups folder.
#[tauri::command]
pub async fn world_open_folder(app: AppHandle, state: S<'_>, instance_id: String, world: Option<String>, backups: Option<bool>) -> Res<()> {
    let inst = instance(&state, &instance_id).await?;
    let dir = if backups.unwrap_or(false) {
        inst.dir.join("backups")
    } else {
        let saves = inst.game_dir().join("saves");
        match world {
            Some(w) if !w.contains(['/', '\\']) && w != ".." => saves.join(w),
            Some(_) => return Err("not a world".into()),
            None => saves,
        }
    };
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    app.opener().open_path(dir.display().to_string(), None::<&str>).map_err(|e| e.to_string())
}

// ---- screenshots ----------------------------------------------------------

#[tauri::command]
pub async fn screenshots_list(app: AppHandle, state: S<'_>, instance_id: String) -> Res<Vec<Screenshot>> {
    let inst = instance(&state, &instance_id).await?;
    let dir = inst.game_dir().join("screenshots");
    if dir.is_dir() {
        app.asset_protocol_scope().allow_directory(&dir, false).map_err(|e| e.to_string())?;
    }
    let game = inst.game_dir();
    blocking(move || Ok(launcher_saves::list_screenshots(&game))).await
}

#[tauri::command]
pub async fn screenshot_delete(state: S<'_>, instance_id: String, file: String) -> Res<()> {
    let inst = instance(&state, &instance_id).await?;
    let t = trash(&state);
    blocking(move || launcher_saves::trash_screenshot(&inst.game_dir(), &file, &t).map(|_| ()).map_err(|e| e.to_string())).await
}

/// Open a screenshot in the system viewer (`reveal`: show it in its folder).
#[tauri::command]
pub async fn screenshot_open(app: AppHandle, state: S<'_>, instance_id: String, file: Option<String>, reveal: Option<bool>) -> Res<()> {
    let inst = instance(&state, &instance_id).await?;
    let dir = inst.game_dir().join("screenshots");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let Some(file) = file else {
        return app.opener().open_path(dir.display().to_string(), None::<&str>).map_err(|e| e.to_string());
    };
    if file.contains(['/', '\\']) || file.starts_with('.') {
        return Err("not a screenshot".into());
    }
    let path = dir.join(file);
    if reveal.unwrap_or(false) {
        app.opener().reveal_item_in_dir(&path).map_err(|e| e.to_string())
    } else {
        app.opener().open_path(path.display().to_string(), None::<&str>).map_err(|e| e.to_string())
    }
}

// ---- servers --------------------------------------------------------------

#[tauri::command]
pub async fn servers_list(state: S<'_>, instance_id: String) -> Res<Vec<Server>> {
    let inst = instance(&state, &instance_id).await?;
    blocking(move || launcher_saves::list_servers(&inst.game_dir()).map_err(|e| e.to_string())).await
}

/// Replace the server list. The game rewrites it while running, so changes
/// are refused then.
#[tauri::command]
pub async fn servers_save(state: S<'_>, instance_id: String, servers: Vec<Server>) -> Res<()> {
    not_running(&state, &instance_id, "change the server list")?;
    let inst = instance(&state, &instance_id).await?;
    blocking(move || launcher_saves::save_servers(&inst.game_dir(), &servers).map_err(|e| e.to_string())).await
}

#[tauri::command]
pub async fn server_ping(address: String) -> Res<ServerStatus> {
    launcher_saves::ping(&address).await.map_err(|e| e.to_string())
}

// ---- skins ----------------------------------------------------------------

#[tauri::command]
pub async fn account_wardrobe(state: S<'_>, id: String) -> Res<Wardrobe> {
    state.accounts.wardrobe(&id).await.map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn account_upload_skin(state: S<'_>, id: String, path: String, variant: SkinVariant) -> Res<Wardrobe> {
    let bytes = tokio::fs::read(&path).await.map_err(|e| format!("{path}: {e}"))?;
    state.accounts.upload_skin(&id, bytes, variant).await.map_err(|e| e.to_string())
}

/// Wear a skin the profile already has (keeps its image, changes the model).
#[tauri::command]
pub async fn account_set_skin_url(state: S<'_>, id: String, url: String, variant: SkinVariant) -> Res<Wardrobe> {
    state.accounts.set_skin_url(&id, &url, variant).await.map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn account_reset_skin(state: S<'_>, id: String) -> Res<Wardrobe> {
    state.accounts.reset_skin(&id).await.map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn account_set_cape(state: S<'_>, id: String, cape: Option<String>) -> Res<Wardrobe> {
    state.accounts.set_cape(&id, cape.as_deref()).await.map_err(|e| e.to_string())
}
