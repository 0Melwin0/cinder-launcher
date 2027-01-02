//! "Goes well with your mods": which mods do people already play together?
//!
//! Modrinth says which mods are inside each modpack, so mods that share many
//! popular packs very likely work together. This only counts; what's installed
//! is compared on this computer and never sent anywhere.

use crate::{InstalledItem, ModsError};
use futures::{stream, StreamExt};
use launcher_providers::{modrinth::accepted_loaders, ContentKind, Provider, Providers, SearchQuery, SortBy, VersionFilter};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

/// Popular packs read per Minecraft version and loader.
const PACKS: usize = 150;
/// Packs hardly anyone plays say little.
const MIN_DOWNLOADS: u64 = 1000;
/// With fewer packs than this, counting means nothing.
const MIN_PACKS: usize = 10;
const KEEP: Duration = Duration::from_secs(7 * 24 * 3600);
const SHOWN: usize = 18;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Suggestion {
    pub id: String,
    pub title: String,
    pub description: String,
    pub icon_url: Option<String>,
    pub downloads: u64,
    pub page_url: String,
    /// How many of the packs have it.
    pub packs: usize,
    /// The installed mod it goes with best, and how many packs have both.
    pub with: String,
    pub both: usize,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Suggestions {
    /// Packs compared; 0 when there are too few for this version.
    pub packs: usize,
    /// Installed mods that the packs could be compared with.
    pub known: usize,
    pub mods: Vec<Suggestion>,
}

/// The mod lists of popular packs, kept for a week.
pub struct PackMods {
    dir: PathBuf,
    /// Held while reading, so two tabs don't fetch the same packs twice.
    loaded: tokio::sync::Mutex<HashMap<String, Arc<Together>>>,
}

#[derive(Serialize, Deserialize)]
struct Pack {
    id: String,
    mods: Vec<String>,
}

impl PackMods {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into(), loaded: Default::default() }
    }

    async fn packs(&self, providers: &Providers, game: &str, loader: &str) -> Result<Arc<Together>, ModsError> {
        // Quilt runs Fabric mods and has few packs of its own.
        let loader = if loader == "quilt" { "fabric" } else { loader };
        let key = format!("{loader}-{game}");
        let mut loaded = self.loaded.lock().await;
        if let Some(t) = loaded.get(&key) {
            return Ok(t.clone());
        }
        let file = self.dir.join(format!("{}.json", key.replace(|c: char| !c.is_ascii_alphanumeric() && c != '.' && c != '-', "_")));
        let fresh = std::fs::metadata(&file).and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|a| a < KEEP));
        let old: Option<Vec<Pack>> = std::fs::read(&file).ok().and_then(|b| serde_json::from_slice(&b).ok());
        let packs = match old {
            Some(p) if fresh => p,
            old => match (fetch(providers, game, loader).await, old) {
                (Ok(p), _) => {
                    // Losing this file only means reading the packs again.
                    if let Err(e) = self.save(&file, &p) {
                        tracing::warn!(error = %e, "could not keep the pack lists");
                    }
                    p
                }
                // Last week's packs beat none.
                (Err(e), Some(p)) => {
                    tracing::info!(error = %e, "using older pack lists");
                    p
                }
                (Err(e), None) => return Err(e),
            },
        };
        let t = Arc::new(Together::new(&packs));
        loaded.insert(key, t.clone());
        Ok(t)
    }

    fn save(&self, file: &PathBuf, packs: &[Pack]) -> std::io::Result<()> {
        std::fs::create_dir_all(&self.dir)?;
        let tmp = file.with_extension("part");
        std::fs::write(&tmp, serde_json::to_vec(packs)?)?;
        std::fs::rename(tmp, file)
    }

    /// Mods that popular packs combine with the installed ones.
    pub async fn suggest(&self, providers: &Providers, items: &[InstalledItem], game: &str, loader: &str, server: bool) -> Result<Suggestions, ModsError> {
        let mods: Vec<&InstalledItem> = items.iter().filter(|i| i.kind == ContentKind::Mod).collect();
        let on_modrinth = |i: &&InstalledItem| i.source.as_ref().filter(|s| s.provider == Provider::Modrinth).map(|s| (s.project_id.clone(), i.title.clone()));
        let enabled: HashMap<String, String> = mods.iter().filter(|i| i.enabled).filter_map(on_modrinth).collect();
        if enabled.is_empty() {
            return Ok(Suggestions::default());
        }
        let t = self.packs(providers, game, loader).await?;
        if t.size < MIN_PACKS {
            return Ok(Suggestions { known: enabled.len(), ..Default::default() });
        }
        let have: HashSet<String> = mods.iter().filter_map(on_modrinth).map(|(id, _)| id).collect();
        // Mods from elsewhere have no Modrinth id, but may be the same mod.
        let plain = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect::<String>();
        // Newer Sodium contains Indium, for example.
        let names: HashSet<String> = mods
            .iter()
            .flat_map(|i| [Some(&i.title), i.mod_id.as_ref()].into_iter().flatten().chain(&i.excludes))
            .map(|n| plain(n))
            .filter(|n| !n.is_empty())
            .collect();

        let picked: Vec<&String> = enabled.keys().collect();
        let mut found = t.companions(&picked, &have);
        found.truncate(100);
        let ids: Vec<String> = found.iter().map(|c| c.id.clone()).collect();
        let info: HashMap<String, _> = providers.modrinth.mod_cards(&ids).await?.into_iter().map(|m| (m.id.clone(), m)).collect();
        let accepted = accepted_loaders(loader);
        let out = found
            .into_iter()
            .filter_map(|c| {
                let m = info.get(&c.id)?;
                let fits = m.is_mod
                    && !m.library
                    && m.game_versions.iter().any(|v| v == game)
                    && m.loaders.iter().any(|l| accepted.contains(l))
                    && if server { m.on_server != Some(false) && !crate::sides::for_players_only(&m.slug) } else { m.on_client != Some(false) }
                    && !names.contains(&plain(&m.title))
                    && !names.contains(&plain(&m.slug));
                fits.then(|| Suggestion {
                    page_url: format!("https://modrinth.com/mod/{}", m.slug),
                    title: m.title.clone(),
                    description: m.description.clone(),
                    icon_url: m.icon_url.clone(),
                    downloads: m.downloads,
                    packs: t.count(&c.id),
                    with: enabled[&c.with].clone(),
                    both: c.both,
                    id: c.id,
                })
            })
            .take(SHOWN)
            .collect();
        Ok(Suggestions { packs: t.size, known: enabled.keys().filter(|id| t.count(id) > 0).count(), mods: out })
    }
}

async fn fetch(providers: &Providers, game: &str, loader: &str) -> Result<Vec<Pack>, ModsError> {
    let mut ids = Vec::new();
    while ids.len() < PACKS {
        let q = SearchQuery {
            kind: ContentKind::Modpack,
            game_version: Some(game.into()),
            loader: Some(loader.into()),
            sort: SortBy::Downloads,
            offset: ids.len() as u32,
            limit: 50,
            ..Default::default()
        };
        let page = providers.modrinth.search(&q).await?;
        let n = page.hits.len();
        let good: Vec<String> = page.hits.into_iter().take_while(|h| h.downloads >= MIN_DOWNLOADS).map(|h| h.id).collect();
        let more = n == 50 && good.len() == n;
        ids.extend(good);
        if !more {
            break;
        }
    }
    let filter = VersionFilter { game_version: Some(game.into()), loaders: vec![loader.into()] };
    let all = ids.len();
    let results: Vec<_> = stream::iter(ids)
        .map(|id| {
            let filter = &filter;
            async move { providers.modrinth.versions(&id, filter).await.map(|v| (id, v)) }
        })
        .buffer_unordered(8)
        .collect()
        .await;
    let mut packs = Vec::new();
    let mut failed = None;
    let mut ok = 0;
    for r in results {
        match r {
            Ok((id, versions)) => {
                ok += 1;
                // Newest first. Packs that don't list their mods are left out.
                let mods: HashSet<String> = versions.into_iter().next().map(|v| v.dependencies.into_iter().filter_map(|d| d.project_id).collect()).unwrap_or_default();
                if mods.len() >= 5 {
                    packs.push(Pack { id, mods: mods.into_iter().collect() });
                }
            }
            Err(e) => failed = Some(e),
        }
    }
    match failed {
        // A few missing packs change little; half of them would be kept for a week.
        Some(e) if ok * 10 < all * 9 => Err(e.into()),
        _ => Ok(packs),
    }
}

struct Companion {
    id: String,
    with: String,
    both: usize,
    score: f64,
}

/// Which packs each mod is in, one bit per pack.
struct Together {
    size: usize,
    at: HashMap<String, Vec<u64>>,
}

impl Together {
    fn new(packs: &[Pack]) -> Self {
        let mut at: HashMap<String, Vec<u64>> = HashMap::new();
        for (i, p) in packs.iter().enumerate() {
            for m in &p.mods {
                at.entry(m.clone()).or_insert_with(|| vec![0; packs.len().div_ceil(64)])[i / 64] |= 1 << (i % 64);
            }
        }
        Self { size: packs.len(), at }
    }

    fn count(&self, id: &str) -> usize {
        self.at.get(id).map_or(0, |b| b.iter().map(|w| w.count_ones() as usize).sum())
    }

    /// Mods that share packs with `picked` more than their popularity alone
    /// explains, best first. Leaves out mods that are common but never share a
    /// pack with a picked one: they clash, or do the same job.
    fn companions(&self, picked: &[&String], skip: &HashSet<String>) -> Vec<Companion> {
        let picked: Vec<(&String, &Vec<u64>, usize)> = picked.iter().filter_map(|p| Some((*p, self.at.get(*p)?, self.count(p)))).collect();
        let mut out: Vec<Companion> = self
            .at
            .iter()
            .filter(|(m, _)| !skip.contains(*m))
            .filter_map(|(m, bits)| {
                let n = self.count(m);
                if n < 3 {
                    return None;
                }
                let (mut score, mut best) = (0.0, None::<(f64, &String, usize)>);
                for (p, at, count) in &picked {
                    let both: usize = bits.iter().zip(*at).map(|(a, b)| (a & b).count_ones() as usize).sum();
                    if both == 0 && (n * count) as f64 / self.size as f64 >= 5.5 {
                        return None;
                    }
                    if both < 2 {
                        continue;
                    }
                    let extra = (both as f64 / *count as f64 - n as f64 / self.size as f64) * (both as f64 / 5.0).min(1.0);
                    if extra > 0.0 {
                        score += extra;
                        if best.is_none_or(|(e, ..)| extra > e) {
                            best = Some((extra, p, both));
                        }
                    }
                }
                let (_, with, both) = best?;
                Some(Companion { id: m.clone(), with: with.clone(), both, score })
            })
            .collect();
        out.sort_by(|a, b| b.score.total_cmp(&a.score).then_with(|| a.id.cmp(&b.id)));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn packs(lists: &[(&str, usize)]) -> Together {
        let mut v = Vec::new();
        for (mods, times) in lists {
            for _ in 0..*times {
                v.push(Pack { id: v.len().to_string(), mods: mods.split(' ').map(String::from).collect() });
            }
        }
        Together::new(&v)
    }

    #[test]
    fn prefers_mods_that_go_together_over_popular_ones() {
        // `everywhere` is in all packs, `addon` only where `create` is.
        let t = packs(&[("create addon everywhere", 20), ("other everywhere", 60)]);
        assert_eq!(t.count("everywhere"), 80);
        let create = "create".to_string();
        let c = t.companions(&[&create], &HashSet::from([create.clone()]));
        assert_eq!(c[0].id, "addon");
        assert_eq!((c[0].with.as_str(), c[0].both), ("create", 20));
        assert!(c.iter().all(|c| c.id != "everywhere"), "being in every pack says nothing about create");
    }

    #[test]
    fn leaves_out_installed_rivals_and_rare_mods() {
        // `lights2` goes with `shaders`, but no pack has it next to `lights1`.
        let t = packs(&[("shaders lights1", 30), ("shaders lights2", 30), ("shaders rare", 2), ("plain", 40)]);
        let (s, l) = ("shaders".to_string(), "lights1".to_string());
        assert!(t.companions(&[&s, &l], &HashSet::from([s.clone(), l.clone()])).is_empty());
        assert_eq!(t.companions(&[&s], &HashSet::from([s.clone()])).len(), 2);
    }
}
