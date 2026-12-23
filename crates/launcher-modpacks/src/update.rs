//! Updating an installed pack without losing the player's changes.
//!
//! Rules, per file, comparing the old lock, the new pack and the disk:
//! - downloaded files new or changed in the pack are fetched; if the player had
//!   disabled the old one (`.disabled`), the new one stays disabled;
//! - files the old pack had and the new one doesn't are removed, but only if
//!   the player didn't change them;
//! - the pack's own files (configs) are written only where the player hasn't
//!   edited them since the last install;
//! - anything the pack never installed is not touched.

use crate::{
    check_downloads, content_meta, extract_overrides, job_for, missing_of, override_hashes, safe_rel, sources_of, ManualFile, PackError, PackInfo, PackLoader, PackLock,
    PackSource,
};
use launcher_download::{Engine, Progress};
use launcher_mods::sha1_file;
use serde::Serialize;
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

const DISABLED: &str = ".disabled";

#[derive(Clone, Debug, Serialize)]
pub struct UpdatePlan {
    pub from_version: String,
    pub to_version: String,
    /// (old, new) when the pack moves to another Minecraft version.
    pub game_version: Option<(String, String)>,
    pub loader: Option<(Option<PackLoader>, Option<PackLoader>)>,
    /// Paths downloaded because they are new in the pack.
    pub added: Vec<String>,
    /// Paths downloaded because the pack has a new version of them.
    pub updated: Vec<String>,
    /// Old pack files removed.
    pub removed: Vec<String>,
    /// Old pack files the player changed: left as they are.
    pub kept_changed: Vec<String>,
    /// Pack config files written (new or untouched by the player).
    pub configs_written: Vec<String>,
    /// Pack config files the player edited: their version is kept.
    pub configs_kept: Vec<String>,
    pub manual: Vec<ManualFile>,
    pub foreign_hosts: Vec<String>,
}

impl UpdatePlan {
    pub fn is_empty(&self) -> bool {
        self.added.is_empty()
            && self.updated.is_empty()
            && self.removed.is_empty()
            && self.configs_written.is_empty()
            && self.game_version.is_none()
            && self.loader.is_none()
    }
}

/// Where a pack file is on disk: its normal path, or with `.disabled`.
fn on_disk(game_dir: &Path, rel: &Path) -> Option<(PathBuf, bool)> {
    let p = game_dir.join(rel);
    if p.is_file() {
        return Some((p, false));
    }
    let mut d = p.into_os_string();
    d.push(DISABLED);
    let d = PathBuf::from(d);
    d.is_file().then_some((d, true))
}

fn hash_of(path: &Path) -> Option<String> {
    sha1_file(path).ok()
}

/// Compare the installed pack with a new version. Blocking: hashes files.
pub fn plan_update(old: &PackLock, new: &PackInfo, new_pack: &Path, game_dir: &Path) -> Result<UpdatePlan, PackError> {
    // Not knowing the new files would look like the pack dropped them all.
    if !new.unresolved.is_empty() {
        return Err(PackError::Invalid(
            "Updating a CurseForge pack needs a CurseForge API key to look up its mods (Settings → Accounts & services).".into(),
        ));
    }
    let mut plan = UpdatePlan {
        from_version: old.version.clone(),
        to_version: new.version.clone(),
        game_version: (old.game_version != new.game_version).then(|| (old.game_version.clone(), new.game_version.clone())),
        loader: (old.loader != new.loader).then(|| (old.loader.clone(), new.loader.clone())),
        added: vec![],
        updated: vec![],
        removed: vec![],
        kept_changed: vec![],
        configs_written: vec![],
        configs_kept: vec![],
        manual: new.manual.clone(),
        foreign_hosts: new.foreign_hosts.clone(),
    };
    let new_paths: HashSet<&str> = new.files.iter().map(|f| f.path.as_str()).collect();

    for f in &new.files {
        let rel = safe_rel(&f.path).expect("checked when read");
        let disk = on_disk(game_dir, &rel).and_then(|(p, _)| hash_of(&p));
        match old.files.get(&f.path) {
            None if disk.is_some() && disk == f.sha1 => {}
            None => plan.added.push(f.path.clone()),
            Some(old_hash) if Some(old_hash) == f.sha1.as_ref() => {
                if disk.is_none() {
                    plan.added.push(f.path.clone());
                }
            }
            Some(_) => {
                if disk != f.sha1 {
                    plan.updated.push(f.path.clone());
                }
            }
        }
    }
    for (path, old_hash) in &old.files {
        if new_paths.contains(path.as_str()) {
            continue;
        }
        let Some(rel) = safe_rel(path) else { continue };
        match on_disk(game_dir, &rel) {
            None => {}
            Some((p, _)) if hash_of(&p).as_ref() == Some(old_hash) => plan.removed.push(path.clone()),
            Some(_) => plan.kept_changed.push(path.clone()),
        }
    }

    for (path, new_hash) in override_hashes(new_pack, &new.override_dirs)? {
        let Some(rel) = safe_rel(&path) else { continue };
        let disk = hash_of(&game_dir.join(&rel));
        match (disk, old.overrides.get(&path)) {
            (None, _) => plan.configs_written.push(path),
            (Some(d), _) if d == new_hash => {}
            (Some(d), Some(old_hash)) if &d == old_hash => plan.configs_written.push(path),
            // Edited by the player, or a file the player made that the pack now also has.
            (Some(_), _) => plan.configs_kept.push(path),
        }
    }
    for v in [&mut plan.added, &mut plan.updated, &mut plan.removed, &mut plan.kept_changed, &mut plan.configs_written, &mut plan.configs_kept] {
        v.sort();
    }
    Ok(plan)
}

/// Apply an update. New files are downloaded to a staging folder first, so a
/// failed download leaves the instance as it was. Returns the plan applied.
#[allow(clippy::too_many_arguments)]
pub async fn apply_update(
    old: &PackLock,
    new: &PackInfo,
    new_pack: &Path,
    instance_dir: &Path,
    game_dir: &Path,
    source: Option<PackSource>,
    engine: &Engine,
    progress: Arc<Progress>,
) -> Result<UpdatePlan, PackError> {
    let plan = {
        let (old, new, pack, game) = (old.clone(), new.clone(), new_pack.to_path_buf(), game_dir.to_path_buf());
        tokio::task::spawn_blocking(move || plan_update(&old, &new, &pack, &game))
            .await
            .map_err(|e| PackError::Invalid(e.to_string()))??
    };

    let staging = instance_dir.join(".pack-update");
    let _ = std::fs::remove_dir_all(&staging);
    let fetch: HashSet<&str> = plan.added.iter().chain(&plan.updated).map(String::as_str).collect();
    let jobs = new
        .files
        .iter()
        .filter(|f| fetch.contains(f.path.as_str()))
        .map(|f| job_for(f, staging.join(safe_rel(&f.path).expect("checked"))))
        .collect();
    let report = engine.download_all(jobs, progress).await;
    if let Some((_, first)) = report.failed.first() {
        let _ = std::fs::remove_dir_all(&staging);
        return Err(PackError::Download { failed: report.failed.len(), first: first.to_string() });
    }

    let fetched: Vec<_> = new.files.iter().filter(|f| fetch.contains(f.path.as_str())).cloned().collect();
    let mut files = check_downloads(&fetched, &staging).inspect_err(|_| {
        let _ = std::fs::remove_dir_all(&staging);
    })?;

    // Everything is here: swap files in.
    for path in &fetch {
        let rel = safe_rel(path).expect("checked");
        let disabled = on_disk(game_dir, &rel).is_some_and(|(_, d)| d);
        if let Some((old_path, _)) = on_disk(game_dir, &rel) {
            std::fs::remove_file(&old_path).map_err(|e| PackError::io(&old_path, e))?;
        }
        let mut dest = game_dir.join(&rel).into_os_string();
        if disabled {
            dest.push(DISABLED);
        }
        let dest = PathBuf::from(dest);
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent).map_err(|e| PackError::io(parent, e))?;
        }
        let from = staging.join(&rel);
        std::fs::rename(&from, &dest).map_err(|e| PackError::io(&dest, e))?;
    }
    let _ = std::fs::remove_dir_all(&staging);
    for path in &plan.removed {
        if let Some((p, _)) = safe_rel(path).and_then(|rel| on_disk(game_dir, &rel)) {
            std::fs::remove_file(&p).map_err(|e| PackError::io(&p, e))?;
        }
    }

    let only: HashSet<String> = plan.configs_written.iter().cloned().collect();
    let written = {
        let (pack, dirs, game) = (new_pack.to_path_buf(), new.override_dirs.clone(), game_dir.to_path_buf());
        tokio::task::spawn_blocking(move || extract_overrides(&pack, &dirs, &game, Some(&only), None))
            .await
            .map_err(|e| PackError::Invalid(e.to_string()))??
    };

    content_meta(instance_dir, game_dir).record_all(sources_of(new, |p| fetch.contains(p) || plan.configs_written.iter().any(|c| c == p)))?;
    files.extend(new.files.iter().filter_map(|f| f.sha1.clone().map(|h| (f.path.clone(), h))));

    // Written configs get their new hash; kept ones keep the old entry, so
    // they still count as the player's edits next time.
    let mut overrides: BTreeMap<String, String> = old.overrides.clone();
    overrides.extend(written);
    let lock = PackLock {
        format: 1,
        pack_format: new.format,
        source: source.or_else(|| old.source.clone()),
        name: new.name.clone(),
        version: new.version.clone(),
        game_version: new.game_version.clone(),
        loader: new.loader.clone(),
        files,
        overrides,
        memory_mb: new.memory_mb,
        missing: missing_of(new),
    };
    lock.save(instance_dir)?;
    Ok(plan)
}
