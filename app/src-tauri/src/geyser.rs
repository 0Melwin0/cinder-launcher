//! The "Let Bedrock players join" switch of a server: installs Geyser and
//! Floodgate, keeps them current, and writes their settings.

use crate::content;
use crate::servers::{blocking, check_port, not_running, properties, s, server, Extra, Res, PROPERTIES, S};
use crate::state::AppState;
use launcher_instance::{Instance, ListQuery, Loader};
use launcher_loaders::LoaderKind;
use launcher_mods::{Conflict, InstallPlan};
use launcher_providers::modrinth::accepted_loaders;
use launcher_providers::{ContentKind, Provider, VersionFilter};
use launcher_server::geyser;
use serde::Serialize;
use std::sync::Arc;
use std::time::Duration;
use tauri::{AppHandle, Emitter};

#[derive(Serialize)]
pub struct Support {
    available: bool,
    /// Why not.
    reason: Option<String>,
    /// Geyser has moved on to a newer Minecraft, so this one gets no updates
    /// and stops working when Bedrock updates.
    outdated: bool,
}

/// Whether a server like this can let Bedrock players in.
#[tauri::command]
pub async fn geyser_support(state: S<'_>, game_version: String, loader: String) -> Res<Support> {
    support(&state, &game_version, &loader).await
}

async fn support(state: &AppState, game: &str, loader: &str) -> Res<Support> {
    let no = |reason: String| Ok(Support { available: false, reason: Some(reason), outdated: false });
    let loader = if loader == "vanilla" { "fabric" } else { loader };
    if !geyser::supports(loader) {
        return no("Geyser, which makes this possible, only runs on Fabric and NeoForge servers.".into());
    }
    let p = content::providers(state).await;
    let mut outdated = false;
    for project in geyser::PROJECTS {
        let filter = VersionFilter { game_version: None, loaders: accepted_loaders(loader) };
        let all = p.versions(Provider::Modrinth, project, &filter).await.map_err(s)?;
        if !all.iter().any(|v| v.game_versions.iter().any(|g| g == game)) {
            let newest = all.first().and_then(|v| v.game_versions.iter().max_by(|a, b| launcher_instance::compare_versions(a, b)));
            let newest = newest.map(|v| format!(" It needs Minecraft {v}.")).unwrap_or_default();
            return no(format!("Geyser, which makes this possible, doesn't support Minecraft {game}.{newest}"));
        }
        outdated |= project == "geyser" && !all.first().is_some_and(|v| v.game_versions.iter().any(|g| g == game));
    }
    Ok(Support { available: true, reason: None, outdated })
}

/// Every port the servers here use, except this one's Bedrock port.
fn used_ports(state: &AppState, but: &str) -> Vec<u16> {
    let mut used = Vec::new();
    for row in state.servers.list(&ListQuery::default()).unwrap_or_default() {
        let Ok(inst) = state.servers.get(&row.id) else { continue };
        used.extend(properties(&inst).map(|p| p.port()));
        if row.id != but {
            used.extend(port_of(&inst));
        }
    }
    used
}

/// The port Bedrock players use, if they can join this server.
pub fn port_of(inst: &Instance) -> Option<u16> {
    let game = inst.game_dir();
    geyser::installed(&game).then(|| geyser::port(&game, inst.config.loader.kind()))
}

/// Turn it on (or change its port), or off.
#[tauri::command]
pub async fn server_bedrock_set(app: AppHandle, state: S<'_>, id: String, on: bool, port: Option<u16>) -> Res<()> {
    not_running(&state, &id, "change this")?;
    let mut inst = server(&state, &id).await?;
    let r = if on { turn_on(&app, &state, &mut inst, port).await } else { turn_off(&inst) };
    // Counts the mods, too.
    let (st, id) = (state.inner().clone(), id);
    let _ = blocking(move || st.servers.update(&id, |_| {}).map_err(s)).await;
    let _ = app.emit("instances-changed", ());
    r
}

async fn turn_on(app: &AppHandle, state: &Arc<AppState>, inst: &mut Instance, port: Option<u16>) -> Res<()> {
    let id = inst.config.id.clone();
    let used = used_ports(state, &id);
    let port = match port {
        Some(p) => {
            check_port(p)?;
            if used.contains(&p) {
                return Err(format!("Port {p} already belongs to a server here. Bedrock players need one of their own."));
            }
            p
        }
        None => port_of(inst).or_else(|| (geyser::DEFAULT_PORT..).find(|p| !used.contains(p))).unwrap_or(geyser::DEFAULT_PORT),
    };
    if !geyser::installed(&inst.game_dir()) {
        let kind = inst.config.loader.kind();
        if let Some(no) = support(state, &inst.config.game_version, kind).await?.reason {
            return Err(no);
        }
        // Geyser is a mod. Fabric runs the same world, and players still join
        // with the plain game.
        let vanilla = kind == "vanilla";
        if vanilla {
            let all = state.loaders.versions(LoaderKind::Fabric, &inst.config.game_version).await.map_err(s)?;
            let v = all.iter().find(|v| v.stable).or(all.first()).ok_or("Fabric has no version for this Minecraft yet.")?;
            inst.config.loader = Loader::Fabric { version: v.version.clone() };
        }
        remove(inst)?; // ones that are switched off
        if let Err(e) = install(app, state, inst).await {
            let _ = remove(inst);
            return Err(e);
        }
        if vanilla {
            let loader = inst.config.loader.clone();
            state.servers.update(&id, |c| c.loader = loader).map_err(s)?;
        }
    }
    geyser::configure(&inst.game_dir(), inst.config.loader.kind(), port, &inst.config.name).map_err(s)?;
    // Bedrock can't sign chat messages, and a server that insists on it mutes them.
    let mut p = properties(inst)?;
    if p.get("enforce-secure-profile") != Some("false") {
        p.set("enforce-secure-profile", "false");
        p.save(&inst.game_dir().join(PROPERTIES)).map_err(s)?;
        Extra::change(inst, |e| e.unsigned_chat = true)?;
    }
    Ok(())
}

fn turn_off(inst: &Instance) -> Res<()> {
    remove(inst)?;
    if Extra::load(inst).unsigned_chat {
        let mut p = properties(inst)?;
        p.set("enforce-secure-profile", "true");
        p.save(&inst.game_dir().join(PROPERTIES)).map_err(s)?;
        Extra::change(inst, |e| e.unsigned_chat = false)?;
    }
    Ok(())
}

fn remove(inst: &Instance) -> Res<()> {
    let cm = content::manager(inst);
    let names: Vec<String> = std::fs::read_dir(inst.game_dir().join("mods"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| geyser::is_part(n))
        .collect();
    for n in names {
        cm.remove(ContentKind::Mod, n.strip_suffix(".disabled").unwrap_or(&n)).map_err(s)?;
    }
    Ok(())
}

async fn install(app: &AppHandle, state: &AppState, inst: &Instance) -> Res<()> {
    let p = content::providers(state).await;
    for project in geyser::PROJECTS {
        // Listed again each time: the second may need what the first brought.
        let have = content::list_items(inst).await?;
        let plan = launcher_mods::plan_install(p, &have, &content::target(inst), Provider::Modrinth, ContentKind::Mod, project, None).await.map_err(s)?;
        if let Some(c) = plan.conflicts.first() {
            return Err(match c {
                Conflict::Missing { title, .. } => format!("{title} has no version for this server."),
                Conflict::Incompatible { title, with } => format!("{title} doesn't work together with {with}."),
                Conflict::ManualDownload { title, .. } => format!("{title} can't be downloaded automatically."),
            });
        }
        content::run_plan(app, state, inst, plan, format!("Bedrock support → {}", inst.config.name)).await?;
    }
    Ok(())
}

/// Before a start: Bedrock updates itself everywhere, and an older Geyser
/// turns the new version away. Without a connection the installed one must do.
pub async fn refresh(app: &AppHandle, state: &AppState, inst: &Instance) {
    let r: Res<()> = async {
        let p = content::providers(state).await;
        let (cm, target) = (content::manager(inst), content::target(inst));
        let have = content::list_items(inst).await?;
        let ours: Vec<_> = have.iter().filter(|i| i.enabled && geyser::is_part(&i.filename)).cloned().collect();
        let updates = tokio::time::timeout(Duration::from_secs(10), launcher_mods::check_updates(p, &cm, &ours, &target))
            .await
            .map_err(|_| "no answer in time")?
            .map_err(s)?;
        let mut all = InstallPlan::default();
        for u in &updates {
            let one = launcher_mods::plan_install(p, &have, &target, u.provider, u.kind, &u.project_id, Some(&u.latest.id)).await.map_err(s)?;
            if !one.conflicts.is_empty() {
                return Err(format!("{} can't be updated", u.filename));
            }
            all.files.extend(one.files);
        }
        content::run_plan(app, state, inst, all, format!("Bedrock support update → {}", inst.config.name)).await.map(|_| ())
    }
    .await;
    if let Err(e) = r {
        tracing::info!(error = %e, "Geyser not updated");
    }
}

/// Geyser listens on the same number for both kinds of connection.
pub fn port_free(port: u16) -> Res<()> {
    let r = std::net::TcpListener::bind(("0.0.0.0", port)).and_then(|_| std::net::UdpSocket::bind(("0.0.0.0", port)));
    r.map(|_| ()).map_err(|e| format!("Port {port}, for Bedrock players, is already in use. Close what uses it, or pick another one under Friends. ({e})"))
}

/// Geyser can keep Java alive after the server has saved and stopped (seen
/// when it's stopped right after starting). The game holds a lock on the world
/// until it is written, so once that is gone for a while, end the process.
pub fn end_if_stuck(state: Arc<AppState>, inst: Instance) {
    tauri::async_runtime::spawn(async move {
        let Some(lock) = properties(&inst).ok().and_then(|p| p.world().ok()).map(|w| inst.game_dir().join(w).join("session.lock")) else { return };
        let id = &inst.config.id;
        let started = state.servers_running.lock().unwrap().get(id).map(|r| r.started_at);
        let (mut was_held, mut free_for) = (false, 0);
        loop {
            {
                let mut all = state.servers_running.lock().unwrap();
                let Some(r) = all.get_mut(id).filter(|r| Some(r.started_at) == started) else { return };
                if free_for >= 10 {
                    tracing::warn!(%id, "the server saved and stopped but its process didn't end; ending it");
                    r.stuck = true;
                    if let Some(k) = r.kill.take() {
                        let _ = k.send(());
                    }
                    return;
                }
            }
            if held(&lock) {
                (was_held, free_for) = (true, 0);
            } else if was_held {
                free_for += 1;
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    });
}

/// Elsewhere Java's locks can't be seen this way, so nothing is ever ended.
#[cfg(not(windows))]
fn held(_: &std::path::Path) -> bool {
    true
}
#[cfg(windows)]
fn held(lock: &std::path::Path) -> bool {
    match std::fs::OpenOptions::new().read(true).write(true).open(lock) {
        Ok(f) => f.try_lock().is_err(),
        // Can't tell: assume it is in use.
        Err(_) => true,
    }
}

