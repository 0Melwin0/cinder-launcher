//! Skins and capes: the saved library, and what each account wears.

use crate::state::AppState;
use base64::Engine as _;
use launcher_auth::{SavedSkin, SkinVariant, Wardrobe};
use serde::Serialize;
use std::path::PathBuf;
use std::sync::Arc;
use tauri::State;

type Res<T> = Result<T, String>;
type S<'a> = State<'a, Arc<AppState>>;

/// Pictures go to the UI as data URLs: WebGL may not read them across sites.
fn data_url(png: &[u8]) -> String {
    format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(png))
}

async fn library<T: Send + 'static>(
    state: &Arc<AppState>,
    f: impl FnOnce(&launcher_auth::SkinLibrary) -> Result<T, launcher_auth::AuthError> + Send + 'static,
) -> Res<T> {
    let s = state.clone();
    tokio::task::spawn_blocking(move || f(&s.skins)).await.map_err(|e| e.to_string())?.map_err(|e| e.to_string())
}

#[derive(Serialize)]
pub struct SkinView {
    #[serde(flatten)]
    skin: SavedSkin,
    image: String,
}

#[tauri::command]
pub async fn skins_list(state: S<'_>) -> Res<Vec<SkinView>> {
    library(&state, |l| {
        Ok(l.list()?.into_iter().filter_map(|skin| Some(SkinView { image: data_url(&l.png(&skin.id).ok()?), skin })).collect())
    })
    .await
}

/// Add picture files to the library; returns the last one's id.
#[tauri::command]
pub async fn skins_add(state: S<'_>, paths: Vec<PathBuf>) -> Res<Option<String>> {
    library(&state, move |l| {
        let mut last = None;
        for p in paths {
            let detail = |e: String| launcher_auth::AuthError::Skin(format!("{}: {e}", p.file_name().unwrap_or_default().to_string_lossy()));
            if std::fs::metadata(&p).map_err(|e| detail(e.to_string()))?.len() > 1024 * 1024 {
                return Err(detail("The image is too large for a skin".into()));
            }
            let bytes = std::fs::read(&p).map_err(|e| detail(e.to_string()))?;
            let name = p.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            last = Some(l.add(&bytes, &name, None).map_err(|e| detail(e.to_string()))?.id);
        }
        Ok(last)
    })
    .await
}

#[tauri::command]
pub async fn skins_update(state: S<'_>, skin: String, name: Option<String>, variant: Option<SkinVariant>) -> Res<()> {
    library(&state, move |l| l.update(&skin, name.as_deref(), variant)).await
}

#[tauri::command]
pub async fn skins_remove(state: S<'_>, skin: String) -> Res<()> {
    library(&state, move |l| l.remove(&skin)).await
}

/// A cape or skin picture from Mojang's texture server.
#[tauri::command]
pub async fn skins_texture(state: S<'_>, url: String) -> Res<String> {
    Ok(data_url(&state.accounts.texture(&url).await.map_err(|e| e.to_string())?))
}

/// Keep the skin an account wears in the library, so it can be worn again.
/// Failing to only costs that copy, so it doesn't fail the request.
async fn remember(state: &Arc<AppState>, w: Wardrobe) -> Wardrobe {
    let Some(active) = w.active_skin().cloned() else { return w };
    let name = format!("{}'s skin", w.name);
    let r: Res<()> = async {
        let (url, variant) = (active.url.clone(), active.variant.clone());
        if library(state, move |l| l.seen(&url, &variant)).await? {
            return Ok(());
        }
        let png = state.accounts.texture(&active.url).await.map_err(|e| e.to_string())?;
        library(state, move |l| {
            let s = l.add(&png, &name, Some(active.variant.clone()))?;
            l.update(&s.id, None, Some(active.variant))?;
            l.worn(&s.id, &active.url)
        })
        .await
    }
    .await;
    if let Err(e) = r {
        tracing::warn!(error = %e, "could not save the current skin to the library");
    }
    w
}

#[tauri::command]
pub async fn account_wardrobe(state: S<'_>, id: String) -> Res<Wardrobe> {
    let w = state.accounts.wardrobe(&id).await.map_err(|e| e.to_string())?;
    Ok(remember(&state, w).await)
}

/// Wear a skin from the library.
#[tauri::command]
pub async fn account_wear_skin(state: S<'_>, id: String, skin: String) -> Res<Wardrobe> {
    let key = skin.clone();
    let (png, variant) = library(&state, move |l| {
        let variant = l.list()?.into_iter().find(|s| s.id == key).map(|s| s.variant).unwrap_or(SkinVariant::Classic);
        Ok((l.png(&key)?, variant))
    })
    .await?;
    let w = state.accounts.upload_skin(&id, png, variant).await.map_err(|e| e.to_string())?;
    if let Some(url) = w.active_skin().map(|s| s.url.clone()) {
        if let Err(e) = library(&state, move |l| l.worn(&skin, &url)).await {
            tracing::warn!(error = %e, "could not mark the skin as worn");
        }
    }
    Ok(w)
}

#[tauri::command]
pub async fn account_reset_skin(state: S<'_>, id: String) -> Res<Wardrobe> {
    let w = state.accounts.reset_skin(&id).await.map_err(|e| e.to_string())?;
    Ok(remember(&state, w).await)
}

#[tauri::command]
pub async fn account_set_cape(state: S<'_>, id: String, cape: Option<String>) -> Res<Wardrobe> {
    state.accounts.set_cape(&id, cape.as_deref()).await.map_err(|e| e.to_string())
}
