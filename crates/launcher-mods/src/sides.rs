//! Which of an instance's mods belong on a server.

use crate::InstalledItem;
use launcher_providers::{ContentKind, DependencyKind, Provider, Providers};
use serde::Serialize;
use std::collections::{HashMap, HashSet};

/// Mods that Cinder keeps off servers although their authors don't call them
/// client-only. Distant Horizons draws far terrain on the player's screen;
/// servers run without it.
const FOR_PLAYERS: [&str; 1] = ["distanthorizons"];

pub(crate) fn for_players_only(mod_id: &str) -> bool {
    FOR_PLAYERS.contains(&mod_id)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    /// Works on, or is needed by, the server.
    Server,
    /// Only for players' own game; can stop a server from starting.
    Client,
    /// Nobody says.
    Unknown,
}

#[derive(Clone, Debug, Serialize)]
pub struct ModSide {
    pub filename: String,
    pub title: String,
    pub version: String,
    pub side: Side,
    pub reason: String,
}

/// Sort the enabled mods. The mod's own file counts most, then its Modrinth
/// page. Without a connection the files alone decide.
pub async fn sides(providers: &Providers, items: &[InstalledItem]) -> Vec<ModSide> {
    let mods: Vec<&InstalledItem> = items.iter().filter(|i| i.kind == ContentKind::Mod && i.enabled).collect();
    let ids: Vec<String> = mods
        .iter()
        .filter_map(|i| i.source.as_ref())
        .filter(|s| s.provider == Provider::Modrinth)
        .map(|s| s.project_id.clone())
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    let on: HashMap<String, Option<bool>> = match providers.modrinth.projects_on_servers(&ids).await {
        Ok(l) => l.into_iter().collect(),
        Err(e) => {
            tracing::info!(error = %e, "Modrinth can't say which mods run on servers");
            HashMap::new()
        }
    };
    let mut out: Vec<ModSide> = mods
        .iter()
        .map(|i| {
            let listed = i.source.as_ref().filter(|s| s.provider == Provider::Modrinth).and_then(|s| on.get(&s.project_id).copied().flatten());
            let (side, reason) = match (i.client_only, listed) {
                _ if i.mod_id.as_deref().is_some_and(for_players_only) => (Side::Client, "Only players need it. The server runs without it."),
                (true, _) => (Side::Client, "Its own file says it only runs on players' computers."),
                (_, Some(false)) => (Side::Client, "Modrinth lists it as client-only."),
                (_, Some(true)) => (Side::Server, "Modrinth says it works on servers."),
                _ => (Side::Unknown, "Its author doesn't say whether it runs on servers."),
            };
            ModSide { filename: i.filename.clone(), title: i.title.clone(), version: i.version.clone(), side, reason: reason.into() }
        })
        .collect();
    // A library listed as client-only still has to come along if a mod that
    // stays needs it. Repeat, since it may need others.
    loop {
        let mut needed: Option<(usize, String)> = None;
        for (k, i) in mods.iter().enumerate().filter(|(k, _)| out[*k].side == Side::Client && !mods[*k].client_only) {
            let Some(id) = i.source.as_ref().map(|s| s.project_id.as_str()) else { continue };
            let by = mods.iter().enumerate().find(|(j, m)| {
                out[*j].side == Side::Server
                    && m.source.iter().flat_map(|s| &s.dependencies).any(|d| d.kind == DependencyKind::Required && d.project_id.as_deref() == Some(id))
            });
            if let Some((_, m)) = by {
                needed = Some((k, m.title.clone()));
                break;
            }
        }
        let Some((k, by)) = needed else { break };
        out[k].side = Side::Server;
        out[k].reason = format!("{by} needs it.");
    }
    out
}
