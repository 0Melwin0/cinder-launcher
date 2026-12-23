//! SQLite index over instance folders. Rebuildable at any time from disk;
//! `sync` only re-reads instances whose `instance.json` or `mods/` changed.

use crate::model::{InstanceConfig, InstanceSummary, CONFIG_FILE, GAME_DIR};
use crate::InstanceError;
use rusqlite::{params, Connection, OptionalExtension};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

const SCHEMA_VERSION: i32 = 1;

pub(crate) struct Index {
    conn: Connection,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SortBy {
    #[default]
    Name,
    LastPlayed,
    Created,
    Version,
}

#[derive(Clone, Debug, Default, serde::Deserialize)]
#[serde(default)]
pub struct ListQuery {
    pub search: String,
    pub favorites_only: bool,
    pub category: Option<String>,
    pub sort: SortBy,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct SyncStats {
    pub scanned: usize,
    pub updated: usize,
    pub removed: usize,
}

fn mtime(path: &Path) -> i64 {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos() as i64)
        .unwrap_or(0)
}

pub(crate) fn count_mods(game_dir: &Path) -> u32 {
    let Ok(rd) = std::fs::read_dir(game_dir.join("mods")) else { return 0 };
    rd.flatten()
        .filter(|e| {
            let n = e.file_name();
            let n = n.to_string_lossy().to_ascii_lowercase();
            n.ends_with(".jar") || n.ends_with(".jar.disabled")
        })
        .count() as u32
}

impl Index {
    pub fn open(path: &Path) -> Result<Self, InstanceError> {
        if let Some(p) = path.parent() {
            std::fs::create_dir_all(p).map_err(|e| InstanceError::io(p, e))?;
        }
        let conn = Connection::open(path)?;
        conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL;")?;
        let version: i32 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if version != SCHEMA_VERSION {
            // Index only: safe to rebuild from disk.
            conn.execute_batch(&format!(
                "DROP TABLE IF EXISTS instances;
                 CREATE TABLE instances(
                    id TEXT PRIMARY KEY, dir TEXT NOT NULL UNIQUE, name TEXT NOT NULL,
                    name_lower TEXT NOT NULL, game_version TEXT NOT NULL, loader TEXT NOT NULL,
                    category TEXT, favorite INTEGER NOT NULL, icon TEXT, created_at INTEGER NOT NULL,
                    last_played INTEGER, play_time INTEGER NOT NULL, mod_count INTEGER NOT NULL,
                    json_mtime INTEGER NOT NULL, mods_mtime INTEGER NOT NULL);
                 PRAGMA user_version = {SCHEMA_VERSION};"
            ))?;
        }
        Ok(Self { conn })
    }

    pub fn upsert(&self, dir: &Path, cfg: &InstanceConfig) -> Result<(), InstanceError> {
        upsert(&self.conn, dir, cfg)
    }

    pub fn remove(&self, id: &str) -> Result<(), InstanceError> {
        self.conn.execute("DELETE FROM instances WHERE id = ?1", [id])?;
        Ok(())
    }
}

fn upsert(conn: &Connection, dir: &Path, cfg: &InstanceConfig) -> Result<(), InstanceError> {
        let game = dir.join(GAME_DIR);
        conn.execute(
            "INSERT INTO instances VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15)
             ON CONFLICT(id) DO UPDATE SET dir=excluded.dir, name=excluded.name, name_lower=excluded.name_lower,
               game_version=excluded.game_version, loader=excluded.loader, category=excluded.category,
               favorite=excluded.favorite, icon=excluded.icon, created_at=excluded.created_at,
               last_played=excluded.last_played, play_time=excluded.play_time, mod_count=excluded.mod_count,
               json_mtime=excluded.json_mtime, mods_mtime=excluded.mods_mtime",
            params![
                cfg.id,
                dir.to_string_lossy(),
                cfg.name,
                cfg.name.to_lowercase(),
                cfg.game_version,
                cfg.loader.kind(),
                cfg.category,
                cfg.favorite,
                cfg.icon,
                cfg.created_at as i64,
                cfg.last_played.map(|v| v as i64),
                cfg.play_time_secs as i64,
                count_mods(&game),
                mtime(&dir.join(CONFIG_FILE)),
                mtime(&game.join("mods")),
            ],
        )?;
        Ok(())
}

impl Index {
    pub fn dir_of(&self, id: &str) -> Result<Option<PathBuf>, InstanceError> {
        Ok(self
            .conn
            .query_row("SELECT dir FROM instances WHERE id = ?1", [id], |r| r.get::<_, String>(0))
            .optional()?
            .map(PathBuf::from))
    }

    /// Bring the index in line with the folders under `root`.
    pub fn sync(&mut self, root: &Path) -> Result<SyncStats, InstanceError> {
        let mut known: HashMap<String, (String, i64, i64)> = HashMap::new();
        {
            let mut stmt = self.conn.prepare("SELECT dir, id, json_mtime, mods_mtime FROM instances")?;
            let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, (r.get(1)?, r.get(2)?, r.get(3)?))))?;
            for row in rows {
                let (dir, v) = row?;
                known.insert(dir, v);
            }
        }
        let mut stats = SyncStats::default();
        let mut seen_ids = std::collections::HashSet::new();
        let tx = self.conn.transaction()?;
        let entries = match std::fs::read_dir(root) {
            Ok(rd) => rd.flatten().collect::<Vec<_>>(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => vec![],
            Err(e) => return Err(InstanceError::io(root, e)),
        };
        {
            for entry in entries {
                let dir = entry.path();
                if entry.file_name().to_string_lossy().starts_with(crate::DELETING_PREFIX) {
                    continue;
                }
                let cfg_path = dir.join(CONFIG_FILE);
                let json_m = mtime(&cfg_path);
                if json_m == 0 {
                    continue;
                }
                stats.scanned += 1;
                let mods_m = mtime(&dir.join(GAME_DIR).join("mods"));
                let key = dir.to_string_lossy().into_owned();
                if let Some((id, jm, mm)) = known.get(&key) {
                    if *jm == json_m && *mm == mods_m {
                        seen_ids.insert(id.clone());
                        continue;
                    }
                }
                match crate::read_config(&dir) {
                    Ok(cfg) => {
                        // A copied folder keeps its id: give the copy a new one.
                        if seen_ids.contains(&cfg.id) {
                            tracing::warn!(dir = %dir.display(), "duplicate instance id; skipping");
                            continue;
                        }
                        upsert(&tx, &dir, &cfg)?;
                        seen_ids.insert(cfg.id);
                        stats.updated += 1;
                    }
                    Err(e) => tracing::warn!(dir = %dir.display(), error = %e, "skipping unreadable instance"),
                }
            }
        }
        // Drop rows whose folder disappeared.
        let mut stale = Vec::new();
        {
            let mut stmt = tx.prepare("SELECT id FROM instances")?;
            for id in stmt.query_map([], |r| r.get::<_, String>(0))? {
                let id = id?;
                if !seen_ids.contains(&id) {
                    stale.push(id);
                }
            }
        }
        for id in &stale {
            tx.execute("DELETE FROM instances WHERE id = ?1", [id])?;
        }
        stats.removed = stale.len();
        tx.commit()?;
        Ok(stats)
    }

    pub fn list(&self, q: &ListQuery) -> Result<Vec<InstanceSummary>, InstanceError> {
        let order = match q.sort {
            SortBy::Name | SortBy::Version => "name_lower ASC",
            SortBy::LastPlayed => "last_played IS NULL, last_played DESC, name_lower ASC",
            SortBy::Created => "created_at DESC",
        };
        let sql = format!(
            "SELECT id, name, game_version, loader, category, favorite, icon, created_at, last_played, play_time, mod_count
             FROM instances
             WHERE (?1 = '' OR name_lower LIKE ?1 ESCAPE '\\' OR game_version LIKE ?1 ESCAPE '\\' OR loader LIKE ?1 ESCAPE '\\')
               AND (?2 = 0 OR favorite = 1)
               AND (?3 IS NULL OR category = ?3)
             ORDER BY {order}"
        );
        let pattern = if q.search.trim().is_empty() {
            String::new()
        } else {
            let escaped = q.search.trim().to_lowercase().replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_");
            format!("%{escaped}%")
        };
        let mut stmt = self.conn.prepare_cached(&sql)?;
        let rows = stmt.query_map(params![pattern, q.favorites_only, q.category], |r| {
            Ok(InstanceSummary {
                id: r.get(0)?,
                name: r.get(1)?,
                game_version: r.get(2)?,
                loader: r.get(3)?,
                category: r.get(4)?,
                favorite: r.get(5)?,
                icon: r.get(6)?,
                created_at: r.get::<_, i64>(7)? as u64,
                last_played: r.get::<_, Option<i64>>(8)?.map(|v| v as u64),
                play_time_secs: r.get::<_, i64>(9)? as u64,
                mod_count: r.get(10)?,
            })
        })?;
        let mut out = rows.collect::<Result<Vec<_>, _>>()?;
        if q.sort == SortBy::Version {
            out.sort_by(|a, b| compare_versions(&b.game_version, &a.game_version).then_with(|| a.name.cmp(&b.name)));
        }
        Ok(out)
    }

    pub fn categories(&self) -> Result<Vec<String>, InstanceError> {
        let mut stmt = self
            .conn
            .prepare("SELECT DISTINCT category FROM instances WHERE category IS NOT NULL ORDER BY category")?;
        let rows = stmt.query_map([], |r| r.get(0))?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }
}

/// Numeric-aware version comparison: `1.10` > `1.9`, `26.4.1` > `1.21.4`.
pub fn compare_versions(a: &str, b: &str) -> std::cmp::Ordering {
    let parts = |s: &str| -> Vec<(u64, String)> {
        s.split(['.', '-', '_', ' '])
            .map(|p| {
                let digits: String = p.chars().take_while(|c| c.is_ascii_digit()).collect();
                (digits.parse().unwrap_or(0), p[digits.len()..].to_string())
            })
            .collect()
    };
    parts(a).cmp(&parts(b))
}
