//! Old versions read assets by name instead of by hash:
//! * `virtual` indexes (1.6 – 1.7.2): `assets/virtual/<index>/<name>`
//! * `map_to_resources` (pre-1.6): `<game dir>/resources/<name>`, plus the
//!   virtual dir (LaunchWrapper loads the window icons from `${game_assets}`)

use crate::LaunchError;
use launcher_mc::assets::AssetIndex;
use launcher_mc::Layout;
use std::path::{Path, PathBuf};

/// Lay out named copies (hard links where possible) if the index needs them.
/// Returns the directory to pass as `${game_assets}`. Blocking.
pub fn prepare_legacy_assets(
    layout: &Layout,
    index_id: &str,
    index: &AssetIndex,
    game_dir: &Path,
) -> Result<Option<PathBuf>, LaunchError> {
    if !index.is_virtual && !index.map_to_resources {
        return Ok(None);
    }
    let virtual_dir = layout.assets().join("virtual").join(index_id);
    let resources_dir = game_dir.join("resources");
    for (name, obj) in &index.objects {
        if obj.hash.len() != 40 {
            continue;
        }
        let src = layout.asset_object(&obj.rel_path());
        // The virtual dir is `${game_assets}`; pre-1.6 LaunchWrapper also reads
        // window icons from it, so fill it for both legacy layouts.
        let mut targets = vec![&virtual_dir];
        if index.map_to_resources {
            targets.push(&resources_dir);
        }
        for base in targets {
            let Some(dest) = safe_join(base, name) else { continue };
            if std::fs::metadata(&dest).is_ok_and(|m| m.len() == obj.size) {
                continue;
            }
            if let Some(parent) = dest.parent() {
                std::fs::create_dir_all(parent).map_err(|e| LaunchError::io(parent, e))?;
            }
            let _ = std::fs::remove_file(&dest);
            if std::fs::hard_link(&src, &dest).is_err() {
                std::fs::copy(&src, &dest).map_err(|e| LaunchError::io(&dest, e))?;
            }
        }
    }
    Ok(Some(virtual_dir))
}

fn safe_join(base: &Path, rel: &str) -> Option<PathBuf> {
    let mut p = base.to_path_buf();
    for part in rel.split('/') {
        match part {
            "" | "." => {}
            ".." => return None,
            _ if part.contains(['\\', ':']) => return None,
            _ => p.push(part),
        }
    }
    Some(p)
}
