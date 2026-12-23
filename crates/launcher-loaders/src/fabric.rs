//! Fabric and Quilt: their meta servers serve complete launcher profiles.
//!
//! - versions: `GET {meta}/v2|v3/versions/loader/{game}`
//! - profile:  `GET {meta}/v2|v3/versions/loader/{game}/{loader}/profile/json`

use crate::{check_profile_id, write_atomic, LoaderError, LoaderKind, LoaderVersion, Loaders};
use serde::Deserialize;

#[derive(Deserialize)]
struct Entry {
    loader: LoaderInfo,
}

#[derive(Deserialize)]
struct LoaderInfo {
    version: String,
    /// Fabric marks stable builds; Quilt doesn't, its betas say so in the
    /// version string.
    #[serde(default)]
    stable: Option<bool>,
}

pub(crate) fn base(loaders: &Loaders, kind: LoaderKind) -> String {
    match kind {
        LoaderKind::Fabric => format!("{}/v2", loaders.endpoints.fabric_meta),
        _ => format!("{}/v3", loaders.endpoints.quilt_meta),
    }
}

pub(crate) fn encode(s: &str) -> String {
    s.chars()
        .map(|c| if c.is_ascii_alphanumeric() || "._-~".contains(c) { c.to_string() } else { format!("%{:02X}", c as u32) })
        .collect()
}

pub(crate) async fn versions(loaders: &Loaders, kind: LoaderKind, game: &str) -> Result<Vec<LoaderVersion>, LoaderError> {
    let url = format!("{}/versions/loader/{}", base(loaders, kind), encode(game));
    let cache = loaders.layout().meta().join("loaders").join(format!("{}-versions-{}.json", kind.slug(), encode(game)));
    // An unknown game version answers 400 on Fabric; treat as "none".
    let entries: Vec<Entry> = match loaders.fetch_json(&url, &cache).await {
        Ok(e) => e,
        Err(e) if e.is_not_found() => vec![],
        Err(e) => return Err(e),
    };
    let mut out: Vec<LoaderVersion> = entries
        .into_iter()
        .map(|e| {
            let stable = e.loader.stable.unwrap_or_else(|| !e.loader.version.contains('-'));
            LoaderVersion { version: e.loader.version, stable, recommended: false }
        })
        .collect();
    // Quilt's list isn't in release order.
    out.sort_by(|a, b| crate::compare_versions(&b.version, &a.version));
    crate::mark_recommended(&mut out);
    // Quilt lists every loader build for every game version, including
    // builds that don't support it. Make sure the recommended one does,
    // otherwise recommend the newest build that does.
    if kind == LoaderKind::Quilt {
        let pick = out.iter().position(|v| v.recommended);
        if let Some(i) = pick {
            if !profile_available(loaders, kind, game, &out[i].version).await {
                out[i].recommended = false;
                for j in 0..out.len().min(5) {
                    if profile_available(loaders, kind, game, &out[j].version).await {
                        out[j].recommended = true;
                        break;
                    }
                }
            }
        }
    }
    Ok(out)
}

/// Fetches (and caches) the profile; false when the server has none.
async fn profile_available(loaders: &Loaders, kind: LoaderKind, game: &str, version: &str) -> bool {
    let (url, cache) = profile_location(loaders, kind, game, version);
    cache.is_file() || loaders.engine.download(launcher_download::Job::new(url, &cache)).await.is_ok()
}

fn profile_location(loaders: &Loaders, kind: LoaderKind, game: &str, version: &str) -> (String, std::path::PathBuf) {
    let url = format!("{}/versions/loader/{}/{}/profile/json", base(loaders, kind), encode(game), encode(version));
    let cache = loaders
        .layout()
        .meta()
        .join("loaders")
        .join(format!("{}-profile-{}-{}.json", kind.slug(), encode(game), encode(version)));
    (url, cache)
}

/// Fetch the profile and write it to `versions/<id>/<id>.json`. Returns the id.
pub(crate) async fn install_profile(loaders: &Loaders, kind: LoaderKind, game: &str, version: &str) -> Result<String, LoaderError> {
    let (url, cache) = profile_location(loaders, kind, game, version);
    let profile: serde_json::Value = match loaders.fetch_json(&url, &cache).await {
        Err(e) if e.is_not_found() => {
            return Err(LoaderError::NotAvailable { loader: kind.name(), version: version.into(), game: game.into() })
        }
        r => r?,
    };
    let id = profile
        .get("id")
        .and_then(|v| v.as_str())
        .ok_or_else(|| LoaderError::Invalid(format!("{} profile has no id", kind.name())))?
        .to_string();
    check_profile_id(&id)?;
    if profile.get("inheritsFrom").and_then(|v| v.as_str()) != Some(game) {
        return Err(LoaderError::Invalid(format!("{} profile {id} does not inherit from {game}", kind.name())));
    }
    let path = loaders.layout().version_json(&id);
    write_atomic(&path, &serde_json::to_vec_pretty(&profile).expect("serializable"))?;
    Ok(id)
}
