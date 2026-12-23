//! Worlds in `saves/`, and zip backups of them in the instance's `backups/`.

use crate::{nbt, SavesError};
use serde::Serialize;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Debug, Serialize)]
pub struct World {
    /// Folder name inside `saves/` (the id used for every action).
    pub folder: String,
    /// The name shown in the game.
    pub name: String,
    /// Unix milliseconds.
    pub last_played: Option<i64>,
    /// survival, creative, adventure or spectator.
    pub game_mode: Option<String>,
    pub hardcore: bool,
    pub cheats: bool,
    /// Minecraft version that last saved it.
    pub version: Option<String>,
    pub size: u64,
    /// `icon.png`, if the world has one.
    pub icon: Option<PathBuf>,
    /// The world could not be read (still listed so it can be backed up).
    pub damaged: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct Backup {
    pub world: String,
    pub file: String,
    pub path: PathBuf,
    /// Unix seconds.
    pub created: u64,
    pub size: u64,
}

/// A world folder name given by the UI: a single plain name.
pub(crate) fn check_name(name: &str) -> Result<(), SavesError> {
    let bad = name.is_empty() || name == "." || name == ".." || name.contains(['/', '\\', ':']) || name.starts_with('.');
    if bad {
        Err(SavesError::Invalid(format!("not a valid name: {name}")))
    } else {
        Ok(())
    }
}

pub(crate) fn dir_size(path: &Path) -> u64 {
    let mut total = 0;
    if let Ok(entries) = std::fs::read_dir(path) {
        for e in entries.flatten() {
            match e.file_type() {
                Ok(t) if t.is_dir() => total += dir_size(&e.path()),
                Ok(_) => total += e.metadata().map(|m| m.len()).unwrap_or(0),
                Err(_) => {}
            }
        }
    }
    total
}

fn read_world(dir: &Path, folder: String) -> World {
    let icon = Some(dir.join("icon.png")).filter(|p| p.is_file());
    let size = dir_size(dir);
    let level = std::fs::read(dir.join("level.dat")).ok().and_then(|b| nbt::read(&b).ok());
    let data = level.as_ref().and_then(|(_, root)| root.get("Data"));
    let Some(data) = data else {
        return World { name: folder.clone(), folder, last_played: None, game_mode: None, hardcore: false, cheats: false, version: None, size, icon, damaged: true };
    };
    let game_mode = data.get("GameType").and_then(|t| t.as_i64()).map(|m| {
        match m {
            0 => "survival",
            1 => "creative",
            2 => "adventure",
            3 => "spectator",
            _ => "unknown",
        }
        .to_string()
    });
    World {
        name: data.get("LevelName").and_then(|t| t.as_str()).filter(|s| !s.is_empty()).unwrap_or(&folder).to_string(),
        last_played: data.get("LastPlayed").and_then(|t| t.as_i64()),
        game_mode,
        hardcore: data.get("hardcore").and_then(|t| t.as_i64()).unwrap_or(0) != 0,
        cheats: data.get("allowCommands").and_then(|t| t.as_i64()).unwrap_or(0) != 0,
        version: data.get("Version").and_then(|v| v.get("Name")).and_then(|t| t.as_str()).map(str::to_string),
        folder,
        size,
        icon,
        damaged: false,
    }
}

/// One world by its path, if there is one.
pub fn world_at(dir: &Path) -> Option<World> {
    let name = dir.file_name()?.to_str()?.to_string();
    (dir.join("level.dat").is_file() || dir.join("level.dat_old").is_file()).then(|| read_world(dir, name))
}

/// Every world, most recently played first.
pub fn list_worlds(game_dir: &Path) -> Vec<World> {
    let saves = game_dir.join("saves");
    let mut out: Vec<World> = std::fs::read_dir(&saves)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().join("level.dat").is_file() || e.path().join("level.dat_old").is_file())
        .filter_map(|e| e.file_name().to_str().map(|n| (e.path(), n.to_string())))
        .map(|(p, n)| read_world(&p, n))
        .collect();
    out.sort_by(|a, b| b.last_played.cmp(&a.last_played).then(a.name.cmp(&b.name)));
    out
}

fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// `YYYY-MM-DD_HH-MM-SS` (UTC) for file names, without a date library.
pub fn stamp(secs: u64) -> String {
    let days = (secs / 86400) as i64;
    let rem = secs % 86400;
    // Howard Hinnant's civil-from-days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}_{:02}-{:02}-{:02}", rem / 3600, rem / 60 % 60, rem % 60)
}

/// Zip a world into `backups_dir/<folder>/<folder> <date>.zip`. Entries are
/// stored under the world's folder name. `session.lock` is left out.
pub fn backup_world(game_dir: &Path, folder: &str, backups_dir: &Path) -> Result<Backup, SavesError> {
    backup_world_in(&game_dir.join("saves"), folder, backups_dir)
}

/// The same for a world directly inside `parent` (a server's folder).
pub fn backup_world_in(parent: &Path, folder: &str, backups_dir: &Path) -> Result<Backup, SavesError> {
    check_name(folder)?;
    let src = parent.join(folder);
    if !src.is_dir() {
        return Err(SavesError::Invalid(format!("there is no world called {folder}")));
    }
    let dir = backups_dir.join(folder);
    std::fs::create_dir_all(&dir).map_err(|e| SavesError::io(&dir, e))?;
    let created = now_secs();
    let mut name = format!("{folder} {}.zip", stamp(created));
    let mut n = 2;
    while dir.join(&name).exists() {
        name = format!("{folder} {} ({n}).zip", stamp(created));
        n += 1;
    }
    let dest = dir.join(&name);
    let tmp = dest.with_extension("part");
    let file = std::fs::File::create(&tmp).map_err(|e| SavesError::io(&tmp, e))?;
    let mut zip = zip::ZipWriter::new(file);
    let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated).large_file(true);
    let mut stack = vec![src.clone()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).map_err(|e| SavesError::io(&d, e))?.flatten() {
            let p = e.path();
            let rel = p.strip_prefix(&src).expect("inside the world");
            let key = format!("{folder}/{}", rel.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/"));
            if p.is_dir() {
                zip.add_directory(format!("{key}/"), opts)?;
                stack.push(p);
            } else if e.file_name() != "session.lock" {
                zip.start_file(key, opts)?;
                // A file the game holds open can still be read on Windows;
                // one that can't is skipped rather than failing the backup.
                match std::fs::File::open(&p) {
                    Ok(mut f) => {
                        std::io::copy(&mut f, &mut zip).map_err(|e| SavesError::io(&p, e))?;
                    }
                    Err(err) => tracing::warn!(file = %p.display(), %err, "skipped in backup"),
                }
            }
        }
    }
    zip.finish()?.flush().map_err(|e| SavesError::io(&tmp, e))?;
    std::fs::rename(&tmp, &dest).map_err(|e| SavesError::io(&dest, e))?;
    let size = std::fs::metadata(&dest).map(|m| m.len()).unwrap_or(0);
    Ok(Backup { world: folder.to_string(), file: name, path: dest, created, size })
}

/// Backups of one world (or all, with `None`), newest first.
pub fn list_backups(backups_dir: &Path, world: Option<&str>) -> Vec<Backup> {
    let mut out = Vec::new();
    let worlds: Vec<String> = match world {
        Some(w) => vec![w.to_string()],
        None => std::fs::read_dir(backups_dir).into_iter().flatten().flatten().filter_map(|e| e.file_name().to_str().map(str::to_string)).collect(),
    };
    for w in worlds {
        for e in std::fs::read_dir(backups_dir.join(&w)).into_iter().flatten().flatten() {
            let p = e.path();
            if p.extension().is_some_and(|x| x == "zip") {
                let meta = e.metadata().ok();
                out.push(Backup {
                    world: w.clone(),
                    file: e.file_name().to_string_lossy().into_owned(),
                    created: meta.as_ref().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0),
                    size: meta.map(|m| m.len()).unwrap_or(0),
                    path: p,
                });
            }
        }
    }
    out.sort_by_key(|b| std::cmp::Reverse(b.created));
    out
}

/// Put a backup back. The world as it is now is backed up first, so a restore
/// can itself be undone. Returns that safety backup, if one was made.
pub fn restore_backup(game_dir: &Path, backups_dir: &Path, world: &str, file: &str) -> Result<Option<Backup>, SavesError> {
    restore_backup_in(&game_dir.join("saves"), backups_dir, world, file)
}

/// The same for a world directly inside `saves` (a server's folder).
pub fn restore_backup_in(saves: &Path, backups_dir: &Path, world: &str, file: &str) -> Result<Option<Backup>, SavesError> {
    check_name(world)?;
    check_name(file)?;
    let zip_path = backups_dir.join(world).join(file);
    let staging = saves.join(format!(".restore-{}", now_secs()));
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::create_dir_all(&staging).map_err(|e| SavesError::io(&staging, e))?;
    let result = (|| {
        let f = std::fs::File::open(&zip_path).map_err(|e| SavesError::io(&zip_path, e))?;
        let mut zip = zip::ZipArchive::new(f)?;
        for i in 0..zip.len() {
            let mut entry = zip.by_index(i)?;
            let Some(rel) = entry.enclosed_name() else {
                return Err(SavesError::Invalid(format!("unsafe path in backup: {}", entry.name())));
            };
            let mut parts = rel.components();
            if parts.next().map(|c| c.as_os_str() != world).unwrap_or(true) {
                return Err(SavesError::Invalid("this backup is for another world".into()));
            }
            let out = staging.join(&rel);
            if entry.is_dir() {
                std::fs::create_dir_all(&out).map_err(|e| SavesError::io(&out, e))?;
            } else {
                if let Some(p) = out.parent() {
                    std::fs::create_dir_all(p).map_err(|e| SavesError::io(p, e))?;
                }
                let mut w = std::fs::File::create(&out).map_err(|e| SavesError::io(&out, e))?;
                std::io::copy(&mut entry, &mut w).map_err(|e| SavesError::io(&out, e))?;
            }
        }
        Ok(())
    })();
    if let Err(e) = result {
        let _ = std::fs::remove_dir_all(&staging);
        return Err(e);
    }
    let target = saves.join(world);
    let safety = if target.exists() { Some(backup_world_in(saves, world, backups_dir)?) } else { None };
    if target.exists() {
        std::fs::remove_dir_all(&target).map_err(|e| SavesError::io(&target, e))?;
    }
    std::fs::rename(staging.join(world), &target).map_err(|e| SavesError::io(&target, e))?;
    let _ = std::fs::remove_dir_all(&staging);
    Ok(safety)
}

pub fn delete_backup(backups_dir: &Path, world: &str, file: &str) -> Result<(), SavesError> {
    check_name(world)?;
    check_name(file)?;
    let p = backups_dir.join(world).join(file);
    std::fs::remove_file(&p).map_err(|e| SavesError::io(&p, e))
}

/// Move a world to the trash folder. Returns where it went.
pub fn trash_world(game_dir: &Path, folder: &str, trash_dir: &Path) -> Result<PathBuf, SavesError> {
    check_name(folder)?;
    let src = game_dir.join("saves").join(folder);
    if !src.is_dir() {
        return Err(SavesError::Invalid(format!("there is no world called {folder}")));
    }
    std::fs::create_dir_all(trash_dir).map_err(|e| SavesError::io(trash_dir, e))?;
    let dest = trash_dir.join(format!("world {folder} {}", stamp(now_secs())));
    match std::fs::rename(&src, &dest) {
        Ok(()) => Ok(dest),
        Err(e) => Err(SavesError::io(&src, e)),
    }
}
