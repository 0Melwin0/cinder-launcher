//! Local dedicated servers. A server is stored like an instance (its own
//! folder under `servers/`, `instance.json` and a `minecraft/` working
//! folder), so everything that manages mods works on it as it is.

use crate::content::{self, instance};
use crate::geyser;
use crate::game::{self, LogEvent, LogView};
use crate::state::AppState;
use launcher_instance::{Instance, InstanceSummary, ListQuery, Loader};
use launcher_launch::{LaunchCommand, LogLine, Session};
use launcher_saves::{Backup, World};
use launcher_server::console::Event;
use launcher_server::players::{self, List, Lists};
use launcher_server::Properties;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tauri::{AppHandle, Emitter, State};
use tauri_plugin_opener::OpenerExt;
use tokio::io::AsyncWriteExt;
use tokio::sync::{mpsc, oneshot, watch};

pub(crate) type Res<T> = Result<T, String>;
pub(crate) type S<'a> = State<'a, Arc<AppState>>;

/// Settings of ours that aren't the server's.
const EXTRA_FILE: &str = "server.json";
pub(crate) const PROPERTIES: &str = "server.properties";

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Extra {
    /// The instance the Join button starts.
    client: Option<String>,
    /// Process id of the running server, to recognise one that outlived Cinder.
    pid: Option<u32>,
    /// The icon was taken from the instance, or chosen; don't fill it in again.
    icon_set: bool,
    /// Chat signing was turned off for Bedrock players.
    pub(crate) unsigned_chat: bool,
}

impl Extra {
    pub(crate) fn load(inst: &Instance) -> Self {
        std::fs::read(inst.dir.join(EXTRA_FILE)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }
    pub(crate) fn change(inst: &Instance, f: impl FnOnce(&mut Self)) -> Res<()> {
        let mut e = Self::load(inst);
        f(&mut e);
        std::fs::write(inst.dir.join(EXTRA_FILE), serde_json::to_vec_pretty(&e).expect("serializable")).map_err(|e| e.to_string())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Phase {
    /// Getting Java and the server's files.
    Preparing,
    /// The process runs, the world is loading.
    Starting,
    Running,
    Stopping,
}

pub struct RunningServer {
    phase: Phase,
    pub(crate) started_at: u64,
    players: BTreeSet<String>,
    port: u16,
    input: Option<mpsc::UnboundedSender<String>>,
    pub(crate) kill: Option<oneshot::Sender<()>>,
    /// It had stopped, but its process had to be ended.
    pub(crate) stuck: bool,
    /// Counts finished `save-all`s.
    saves: watch::Sender<u32>,
}

#[derive(Clone, Serialize)]
pub struct ServerState {
    id: String,
    /// `None`: not running.
    phase: Option<Phase>,
    started_at: Option<u64>,
    players: Vec<String>,
    port: Option<u16>,
    /// Why it isn't running any more, if that was unexpected.
    error: Option<String>,
}

fn state_of(state: &AppState, id: &str, error: Option<String>) -> ServerState {
    let all = state.servers_running.lock().unwrap();
    let r = all.get(id);
    ServerState {
        id: id.to_string(),
        phase: r.map(|r| r.phase),
        started_at: r.map(|r| r.started_at),
        players: r.map(|r| r.players.iter().cloned().collect()).unwrap_or_default(),
        port: r.map(|r| r.port),
        error,
    }
}

fn emit(app: &AppHandle, state: &AppState, id: &str, error: Option<String>) {
    let _ = app.emit("server-state", state_of(state, id, error));
}

pub(crate) async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Res<T> + Send + 'static) -> Res<T> {
    tokio::task::spawn_blocking(f).await.map_err(|e| e.to_string())?
}

pub(crate) fn s<E: std::fmt::Display>(e: E) -> String {
    e.to_string()
}

pub(crate) async fn server(state: &Arc<AppState>, id: &str) -> Res<Instance> {
    let (st, id) = (state.clone(), id.to_string());
    blocking(move || st.servers.get(&id).map_err(s)).await
}

fn is_running(state: &AppState, id: &str) -> bool {
    state.servers_running.lock().unwrap().contains_key(id)
}

pub(crate) fn not_running(state: &AppState, id: &str, what: &str) -> Res<()> {
    if is_running(state, id) {
        Err(format!("Stop the server before you {what}."))
    } else {
        Ok(())
    }
}

pub(crate) fn properties(inst: &Instance) -> Res<Properties> {
    Properties::load(&inst.game_dir().join(PROPERTIES)).map_err(s)
}

fn total_memory_mb() -> u32 {
    crate::packs::system_memory_mb()
}

// ---- list and details -----------------------------------------------------

#[derive(Serialize)]
pub struct ServerRow {
    #[serde(flatten)]
    summary: InstanceSummary,
    port: u16,
}

#[tauri::command]
pub async fn servers_all(state: S<'_>) -> Res<Vec<ServerRow>> {
    let st = state.inner().clone();
    blocking(move || {
        let q = ListQuery::default();
        let rows = st.servers.list(&q).map_err(s)?;
        Ok(rows
            .into_iter()
            .map(|summary| ServerRow {
                port: st.servers.get(&summary.id).ok().and_then(|i| properties(&i).ok()).map_or(25565, |p| p.port()),
                summary,
            })
            .collect())
    })
    .await
}

#[tauri::command]
pub fn servers_states(state: S<'_>) -> Vec<ServerState> {
    let ids: Vec<String> = state.servers_running.lock().unwrap().keys().cloned().collect();
    ids.iter().map(|id| state_of(&state, id, None)).collect()
}

#[derive(Serialize)]
pub struct ServerDetails {
    config: launcher_instance::InstanceConfig,
    dir: String,
    eula: bool,
    port: u16,
    properties: BTreeMap<String, String>,
    world_folder: String,
    world: Option<World>,
    /// This computer's address on the local network.
    lan: Option<String>,
    /// The instance the Join button starts, if it still exists.
    client: Option<String>,
    system_memory_mb: u32,
    mod_count: u32,
    /// The port for Bedrock players, if they can join.
    bedrock_port: Option<u16>,
}

#[tauri::command]
pub async fn server_details(state: S<'_>, id: String) -> Res<ServerDetails> {
    let inst = server(&state, &id).await?;
    let st = state.inner().clone();
    blocking(move || {
        let p = properties(&inst)?;
        let folder = p.world().map_err(s)?;
        let game = inst.game_dir();
        Ok(ServerDetails {
            eula: launcher_server::eula_accepted(&game),
            port: p.port(),
            properties: p.pairs().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
            world: launcher_saves::world_at(&game.join(&folder)),
            world_folder: folder,
            lan: lan_address(),
            client: Extra::load(&inst).client.filter(|c| st.instances.get(c).is_ok()),
            system_memory_mb: total_memory_mb(),
            mod_count: inst.mod_count(),
            bedrock_port: geyser::port_of(&inst),
            dir: game.display().to_string(),
            config: inst.config,
        })
    })
    .await
}

/// The address other computers at home reach this one by. Choosing a route
/// needs a destination, but nothing is sent.
fn lan_address() -> Option<String> {
    let u = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    u.connect("192.0.2.1:9").ok()?;
    let ip = u.local_addr().ok()?.ip();
    (!ip.is_loopback() && !ip.is_unspecified()).then(|| ip.to_string())
}

#[derive(Serialize)]
pub struct Suggestions {
    port: u16,
    system_memory_mb: u32,
}

/// A port no other server here uses, and this computer's memory.
#[tauri::command]
pub async fn server_suggest(state: S<'_>) -> Res<Suggestions> {
    let used: Vec<u16> = servers_all(state).await?.iter().map(|r| r.port).collect();
    Ok(Suggestions { port: (25565..).find(|p| !used.contains(p)).unwrap_or(25565), system_memory_mb: total_memory_mb() })
}

// ---- create, change, delete -----------------------------------------------

/// Which of an instance's mods belong on a server.
#[tauri::command]
pub async fn server_mod_sides(state: S<'_>, instance_id: String) -> Res<Vec<launcher_mods::ModSide>> {
    let inst = instance(&state, &instance_id).await?;
    // Names and Modrinth ids help; without a connection the files must do.
    if let Err(e) = content::identify(&state, &inst).await {
        tracing::info!(error = %e, "could not look up mods");
    }
    let items = content::list_items(&inst).await?;
    Ok(launcher_mods::sides(content::providers(&state).await, &items).await)
}

#[derive(Deserialize)]
pub struct NewServer {
    name: String,
    game_version: String,
    loader: Loader,
    memory_mb: u32,
    port: u16,
    /// The user ticked "I accept the Minecraft EULA".
    eula: bool,
    /// Make the default account an operator.
    op_me: bool,
    properties: BTreeMap<String, String>,
    from: Option<FromInstance>,
}

#[derive(Clone, Deserialize)]
pub struct FromInstance {
    instance_id: String,
    /// Mod files to bring.
    mods: Vec<String>,
    configs: bool,
    /// Folder in the instance's `saves/`.
    world: Option<String>,
}

#[tauri::command]
pub async fn server_create(app: AppHandle, state: S<'_>, new: NewServer) -> Res<String> {
    if let Some((_, v)) = game::loader_of(&new.loader) {
        if v.trim().is_empty() {
            return Err("Pick a loader version.".into());
        }
    }
    check_port(new.port)?;
    let source = match &new.from {
        Some(f) => {
            if f.world.is_some() && state.running.lock().unwrap().contains_key(&f.instance_id) {
                return Err("Close the game before you copy its world.".into());
            }
            Some((instance(&state, &f.instance_id).await?, f.clone()))
        }
        None => None,
    };
    let me = state.accounts.default_account().ok().flatten();
    let st = state.inner().clone();
    let inst = blocking(move || {
        let inst = st.servers.create(&new.name, &new.game_version, new.loader.clone()).map_err(s)?;
        let r = fill(&st, &inst, &new, source, me.map(|m| (m.name, m.id)));
        if let Err(e) = r {
            // Half a server is no use.
            let _ = st.servers.delete(&inst.config.id);
            return Err(e);
        }
        Ok(inst)
    })
    .await?;
    let _ = app.emit("instances-changed", ());
    // Download everything now so the first start is quick.
    let (app2, st, id) = (app.clone(), state.inner().clone(), inst.config.id.clone());
    tauri::async_runtime::spawn(async move {
        if let Err(e) = prepare(&app2, &st, &inst, false).await {
            tracing::warn!(error = %e, "preparing new server failed");
        }
    });
    Ok(id)
}

fn fill(state: &AppState, inst: &Instance, new: &NewServer, source: Option<(Instance, FromInstance)>, me: Option<(String, String)>) -> Res<()> {
    let game = inst.game_dir();
    let mut p = Properties::default();
    p.set("server-port", &new.port.to_string());
    p.set("motd", &new.name);
    // New versions turn it on when it isn't set, which would shut everyone out.
    p.set("white-list", "false");
    set_properties(&mut p, &new.properties, &new.game_version)?;
    p.save(&game.join(PROPERTIES)).map_err(s)?;
    if new.eula {
        launcher_server::accept_eula(&game).map_err(s)?;
    }
    if let Some((name, uuid)) = me {
        players::add(&game, List::Whitelist, &name, &uuid, &timestamp()).map_err(s)?;
        if new.op_me {
            players::add(&game, List::Ops, &name, &uuid, &timestamp()).map_err(s)?;
        }
    }
    if let Some((from, f)) = source {
        copy_mods(&from, inst, |name| f.mods.iter().any(|m| m == name))?;
        if f.configs {
            launcher_server::copy_configs(&from.game_dir(), &game).map_err(s)?;
        }
        if let Some(w) = &f.world {
            if w.contains(['/', '\\', ':']) || w.starts_with('.') {
                return Err("not a world".into());
            }
            launcher_server::copy_world(&from.game_dir().join("saves").join(w), &game.join(p.world().map_err(s)?)).map_err(s)?;
        }
        server_icon_from(state, &from, inst);
        // It can only be joined with the same version and loader.
        if from.config.game_version == inst.config.game_version && from.config.loader.kind() == inst.config.loader.kind() {
            Extra::change(inst, |e| e.client = Some(from.config.id.clone()))?;
        }
    }
    // Last, so the list counts the copied mods.
    state.servers.update(&inst.config.id, |c| c.java.max_memory_mb = Some(new.memory_mb.clamp(512, 65536))).map_err(s)?;
    Ok(())
}

/// Give a server (or an instance made from one) the other's icon.
fn take_icon(from: &Instance, manager: &launcher_instance::InstanceManager, to: &str) -> Res<()> {
    match from.config.icon.as_deref() {
        None => Ok(()),
        Some(i) => match i.strip_prefix("custom:") {
            Some(ext) => crate::commands::copy_icon(manager, to, &from.dir.join(format!("icon.{ext}"))),
            None => manager.update(to, |c| c.icon = Some(i.to_string())).map(|_| ()).map_err(s),
        },
    }
}

/// Take the instance's icon, also for the in-game server list unless there is
/// a picture for that already. A missing or odd picture stops nothing.
fn server_icon_from(state: &AppState, from: &Instance, server: &Instance) {
    let r = take_icon(from, &state.servers, &server.config.id).and_then(|_| {
        let game = server.game_dir();
        let Some(ext) = from.config.icon.as_deref().and_then(|i| i.strip_prefix("custom:")) else { return Ok(()) };
        if game.join(launcher_server::icon::FILE).exists() {
            return Ok(());
        }
        let bytes = std::fs::read(from.dir.join(format!("icon.{ext}"))).map_err(s)?;
        launcher_server::icon::write(&game, &bytes).map_err(s)
    });
    if let Err(e) = r {
        tracing::info!(error = %e, "server icon not set");
    }
    let _ = Extra::change(server, |e| e.icon_set = true);
}

/// Servers made before they got icons take their instance's. Returns how many
/// changed.
pub fn fill_icons(state: &AppState) -> usize {
    let mut changed = 0;
    for row in state.servers.list(&ListQuery::default()).unwrap_or_default() {
        let Ok(server) = state.servers.get(&row.id) else { continue };
        let extra = Extra::load(&server);
        if extra.icon_set || server.config.icon.is_some() {
            continue;
        }
        if let Some(from) = extra.client.and_then(|c| state.instances.get(&c).ok()).filter(|i| i.config.icon.is_some()) {
            server_icon_from(state, &from, &server);
            changed += 1;
        }
    }
    changed
}

/// Choose the server's picture, in Cinder and in the game's server list.
/// Nothing chosen removes it.
#[tauri::command]
pub async fn server_set_icon(app: AppHandle, state: S<'_>, id: String, path: Option<PathBuf>) -> Res<()> {
    let inst = server(&state, &id).await?;
    let st = state.inner().clone();
    blocking(move || {
        match path {
            Some(p) => {
                crate::commands::copy_icon(&st.servers, &id, &p)?;
                launcher_server::icon::write(&inst.game_dir(), &std::fs::read(&p).map_err(s)?).map_err(s)?;
            }
            None => {
                let file = inst.game_dir().join(launcher_server::icon::FILE);
                if file.exists() {
                    std::fs::remove_file(file).map_err(s)?;
                }
                st.servers.update(&id, |c| c.icon = None).map_err(s)?;
            }
        }
        Extra::change(&inst, |e| e.icon_set = true)
    })
    .await?;
    let _ = app.emit("instances-changed", ());
    Ok(())
}

/// Copy mods and what is known about them.
fn copy_mods(from: &Instance, to: &Instance, wanted: impl Fn(&str) -> bool) -> Res<()> {
    let (src, dst) = (from.game_dir().join("mods"), to.game_dir().join("mods"));
    std::fs::create_dir_all(&dst).map_err(s)?;
    for e in std::fs::read_dir(&src).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if e.path().is_file() && wanted(&name) {
            std::fs::copy(e.path(), dst.join(&name)).map_err(|err| format!("{name}: {err}"))?;
        }
    }
    let known = from.dir.join("content.json");
    if known.is_file() {
        std::fs::copy(&known, to.dir.join("content.json")).map_err(s)?;
    }
    Ok(())
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct ServerPatch {
    name: Option<String>,
    memory_mb: Option<u32>,
    jvm_args: Option<String>,
    /// Empty = choose automatically.
    java_path: Option<String>,
    /// Empty = none.
    client: Option<String>,
    properties: BTreeMap<String, String>,
}

#[tauri::command]
pub async fn server_update(app: AppHandle, state: S<'_>, id: String, patch: ServerPatch) -> Res<()> {
    let inst = server(&state, &id).await?;
    let st = state.inner().clone();
    blocking(move || {
        if !patch.properties.is_empty() {
            let mut p = properties(&inst)?;
            set_properties(&mut p, &patch.properties, &inst.config.game_version)?;
            // Only when it changes: moving both at once saves this one first.
            if patch.properties.contains_key("server-port") && geyser::port_of(&inst) == Some(p.port()) {
                return Err(format!("Bedrock players already use port {}. Pick another one, or change theirs first.", p.port()));
            }
            p.save(&inst.game_dir().join(PROPERTIES)).map_err(s)?;
        }
        if let Some(c) = patch.client {
            Extra::change(&inst, |e| e.client = (!c.is_empty()).then_some(c))?;
        }
        st.servers
            .update(&inst.config.id, |c| {
                if let Some(n) = patch.name {
                    c.name = n;
                }
                if let Some(m) = patch.memory_mb {
                    c.java.max_memory_mb = Some(m.clamp(512, 65536));
                }
                if let Some(a) = patch.jvm_args {
                    c.java.jvm_args = launcher_launch::split_command(&a);
                }
                if let Some(j) = patch.java_path {
                    c.java.path = (!j.trim().is_empty()).then(|| PathBuf::from(j.trim()));
                }
            })
            .map(|_| ())
            .map_err(s)
    })
    .await?;
    let _ = app.emit("instances-changed", ());
    Ok(())
}

pub(crate) fn check_port(port: u16) -> Res<()> {
    if port < 1024 {
        Err("Pick a port from 1024 to 65535. Minecraft's own is 25565.".into())
    } else {
        Ok(())
    }
}

/// Names for game modes and difficulties were numbers before 1.14.
fn set_properties(p: &mut Properties, new: &BTreeMap<String, String>, game: &str) -> Res<()> {
    let numbers = game.starts_with("1.") && launcher_instance::compare_versions(game, "1.14").is_lt();
    for (k, v) in new {
        if k == "server-port" {
            check_port(v.trim().parse().map_err(|_| format!("{v} isn't a port number."))?)?;
        }
        if k == "level-name" {
            continue; // decides which folder is backed up and replaced
        }
        let index = |names: &[&str]| names.iter().position(|n| n == v).map(|i| i.to_string());
        let old = match k.as_str() {
            "gamemode" if numbers => index(&["survival", "creative", "adventure", "spectator"]),
            "difficulty" if numbers => index(&["peaceful", "easy", "normal", "hard"]),
            _ => None,
        };
        p.set(k, old.as_deref().unwrap_or(v));
    }
    Ok(())
}

#[tauri::command]
pub async fn server_accept_eula(state: S<'_>, id: String) -> Res<()> {
    let inst = server(&state, &id).await?;
    launcher_server::accept_eula(&inst.game_dir()).map_err(s)
}

#[tauri::command]
pub async fn server_delete(app: AppHandle, state: S<'_>, id: String) -> Res<()> {
    not_running(&state, &id, "delete it")?;
    if state.tasks.running_for(&id) {
        return Err("Wait for this server's downloads to finish before deleting it.".into());
    }
    let st = state.inner().clone();
    let r = blocking(move || st.servers.delete(&id).map_err(s)).await;
    let _ = app.emit("instances-changed", ());
    r
}

/// `what`: nothing for the server's folder, or `properties`, `world`, `backups`.
#[tauri::command]
pub async fn server_open(app: AppHandle, state: S<'_>, id: String, what: Option<String>) -> Res<()> {
    let inst = server(&state, &id).await?;
    let path = match what.as_deref() {
        None => inst.game_dir(),
        Some("properties") => inst.game_dir().join(PROPERTIES),
        Some("world") => inst.game_dir().join(properties(&inst)?.world().map_err(s)?),
        Some("backups") => inst.dir.join("backups"),
        Some(_) => return Err("unknown folder".into()),
    };
    if !path.exists() {
        if what.as_deref() == Some("world") {
            return Err("There is no world yet. It's made when the server first starts.".into());
        }
        std::fs::create_dir_all(&path).map_err(s)?;
    }
    app.opener().open_path(path.display().to_string(), None::<&str>).map_err(s)
}

/// Make an instance with the server's version, loader and mods to join with.
#[tauri::command]
pub async fn server_make_client(app: AppHandle, state: S<'_>, id: String) -> Res<String> {
    let inst = server(&state, &id).await?;
    let st = state.inner().clone();
    let new = blocking(move || {
        let c = &inst.config;
        let new = st.instances.create(&format!("{} (play)", c.name), &c.game_version, c.loader.clone()).map_err(s)?;
        if let Err(e) = copy_mods(&inst, &new, |n| n.ends_with(".jar") && !launcher_server::geyser::is_part(n)).and_then(|_| launcher_server::copy_configs(&inst.game_dir(), &new.game_dir()).map_err(s)) {
            let _ = st.instances.delete(&new.config.id);
            return Err(e);
        }
        st.instances.update(&new.config.id, |_| {}).map_err(s)?; // counts the copied mods
        if let Err(e) = take_icon(&inst, &st.instances, &new.config.id) {
            tracing::info!(error = %e, "icon not copied");
        }
        Extra::change(&inst, |e| e.client = Some(new.config.id.clone()))?;
        Ok(new)
    })
    .await?;
    let _ = app.emit("instances-changed", ());
    Ok(new.config.id)
}

// ---- running --------------------------------------------------------------

/// Java and the server's files. Returns Java and its arguments.
async fn prepare(app: &AppHandle, state: &AppState, inst: &Instance, force: bool) -> Res<(PathBuf, Vec<String>)> {
    let c = &inst.config;
    let version = state.loaders.game_version(&c.game_version).await.map_err(s)?;
    let java = game::pick_java(app, state, &c.id, &c.java, &c.game_version, version.java_version.as_ref()).await?;
    let loader = game::loader_of(&c.loader);
    let title = match loader {
        Some((k, v)) => format!("{} {v} server", k.name()),
        None => format!("Minecraft {} server", c.game_version),
    };
    let (task, progress) = state.tasks.start(title, Some(c.id.clone()));
    let _ = app.emit("tasks-changed", ());
    let lock = state.server_installs.lock().await; // two installers in one folder would clash
    let r = state.loaders.install_server(&version, loader, &inst.game_dir(), &java, force, progress).await.map_err(s);
    drop(lock);
    state.tasks.finish(task, r.as_ref().map(|_| ()).map_err(Clone::clone));
    let _ = app.emit("tasks-changed", ());
    Ok((java, r?))
}

#[tauri::command]
pub async fn server_repair(app: AppHandle, state: S<'_>, id: String) -> Res<()> {
    not_running(&state, &id, "repair it")?;
    let inst = server(&state, &id).await?;
    prepare(&app, &state, &inst, true).await.map(|_| ())
}

/// Start the server. Returns once its process runs; the rest arrives as events.
#[tauri::command]
pub async fn server_start(app: AppHandle, state: S<'_>, id: String) -> Res<()> {
    if state.moving.load(std::sync::atomic::Ordering::SeqCst) {
        return Err("The data folder is being moved. Wait until that's done.".into());
    }
    let inst = server(&state, &id).await?;
    if !launcher_server::eula_accepted(&inst.game_dir()) {
        return Err("Accept the Minecraft EULA first.".into());
    }
    let p = properties(&inst)?;
    p.world().map_err(s)?;
    let port = p.port();
    {
        let mut all = state.servers_running.lock().unwrap();
        if all.contains_key(&id) {
            return Err("This server is already running.".into());
        }
        let r = RunningServer {
            phase: Phase::Preparing,
            started_at: game::now(),
            players: BTreeSet::new(),
            port,
            input: None,
            kill: None,
            stuck: false,
            saves: watch::channel(0).0,
        };
        all.insert(id.clone(), r);
    }
    emit(&app, &state, &id, None);
    let r = start(&app, state.inner(), &inst, port).await;
    if let Err(e) = &r {
        state.servers_running.lock().unwrap().remove(&id);
        emit(&app, &state, &id, Some(e.clone()));
    }
    r
}

async fn start(app: &AppHandle, state: &Arc<AppState>, inst: &Instance, port: u16) -> Res<()> {
    let id = inst.config.id.clone();
    port_free(inst, port)?;
    if let Some(p) = geyser::port_of(inst) {
        geyser::port_free(p)?;
        geyser::refresh(app, state, inst).await;
    }
    let (java, server_args) = prepare(app, state, inst, false).await?;
    let j = &inst.config.java;
    let mut args = Vec::new();
    args.push(format!("-Xmx{}M", j.max_memory_mb.unwrap_or(4096)));
    args.extend(j.jvm_args.iter().cloned());
    args.extend(server_args);
    let cmd = LaunchCommand::new(java, args, inst.game_dir());
    let (tx, rx) = mpsc::unbounded_channel::<LogLine>();
    let mut process = cmd.spawn_with_console(&inst.dir.join("console.log"), Some(tx)).map_err(s)?;
    let mut stdin = process.take_stdin().ok_or("the server has no console")?;
    let (input, mut lines) = mpsc::unbounded_channel::<String>();
    let (kill, killed) = oneshot::channel();
    state.logs.lock().unwrap().remove(&id);
    let _ = Extra::change(inst, |e| e.pid = process.pid);
    if let Some(r) = state.servers_running.lock().unwrap().get_mut(&id) {
        r.phase = Phase::Starting;
        r.started_at = game::now();
        r.input = Some(input);
        r.kill = Some(kill);
    }
    let _ = app.emit("server-log-cleared", &id);
    emit(app, state, &id, None);

    tauri::async_runtime::spawn(async move {
        while let Some(l) = lines.recv().await {
            if stdin.write_all(format!("{l}\n").as_bytes()).await.is_err() || stdin.flush().await.is_err() {
                break;
            }
        }
    });
    let pump = tauri::async_runtime::spawn(pump(app.clone(), state.clone(), inst.clone(), rx));
    let (app, state, inst) = (app.clone(), state.clone(), inst.clone());
    tauri::async_runtime::spawn(async move {
        let status = process.wait_or_stop(killed).await;
        let was_ready = pump.await.unwrap_or(false);
        let last = state.servers_running.lock().unwrap().remove(&id);
        let stopping = last.as_ref().is_some_and(|r| r.phase == Phase::Stopping || r.stuck);
        let _ = Extra::change(&inst, |e| e.pid = None);
        if let Some(r) = &last {
            let (st, id, at) = (state.clone(), id.clone(), r.started_at);
            let _ = tokio::task::spawn_blocking(move || st.servers.record_play(&id, at, game::now().saturating_sub(at))).await;
        }
        let error = match status {
            Err(e) => Some(e.to_string()),
            _ if stopping => None,
            Ok(st) if !was_ready => Some(format!("The server stopped before it was ready{}. The console shows why.", code(&st))),
            Ok(st) if !st.success() => Some(format!("The server crashed{}. The console shows why.", code(&st))),
            Ok(_) => None, // someone used /stop in the game
        };
        emit(&app, &state, &id, error);
        let _ = app.emit("instances-changed", ());
    });
    Ok(())
}

fn code(st: &std::process::ExitStatus) -> String {
    st.code().map(|c| format!(" (exit code {c})")).unwrap_or_default()
}

/// Forward the console in batches and follow what happens. Returns whether
/// the server got ready.
async fn pump(app: AppHandle, state: Arc<AppState>, inst: Instance, mut rx: mpsc::UnboundedReceiver<LogLine>) -> bool {
    let id = inst.config.id.clone();
    let mut ready = false;
    let mut batch: Vec<LogLine> = Vec::new();
    let mut tick = tokio::time::interval(Duration::from_millis(100));
    loop {
        let open = tokio::select! {
            line = rx.recv() => match line {
                Some(l) => {
                    if let Some(ev) = launcher_server::console::read(&l.text) {
                        ready |= ev == Event::Ready;
                        if ev == Event::Stopping && geyser::port_of(&inst).is_some() {
                            geyser::end_if_stuck(state.clone(), inst.clone());
                        }
                        follow(&app, &state, &id, ev);
                    }
                    batch.push(l);
                    continue;
                }
                None => false,
            },
            _ = tick.tick() => true,
        };
        if !batch.is_empty() {
            state.push_logs(&id, &batch);
            let _ = app.emit("game-log", LogEvent { id: &id, lines: batch.iter().map(LogView::from).collect() });
            batch.clear();
        }
        if !open {
            return ready;
        }
    }
}

fn follow(app: &AppHandle, state: &AppState, id: &str, ev: Event) {
    {
        let mut all = state.servers_running.lock().unwrap();
        let Some(r) = all.get_mut(id) else { return };
        match ev {
            Event::Ready if r.phase == Phase::Starting => r.phase = Phase::Running,
            Event::Ready | Event::Stopping => {}
            Event::Saved => r.saves.send_modify(|n| *n += 1),
            Event::Joined(n) => {
                r.players.insert(n);
            }
            Event::Left(n) => {
                r.players.remove(&n);
            }
        }
    }
    emit(app, state, id, None);
}

fn port_free(inst: &Instance, port: u16) -> Res<()> {
    let Err(e) = std::net::TcpListener::bind(("0.0.0.0", port)) else { return Ok(()) };
    let left_over = Extra::load(inst).pid.filter(|pid| {
        let pid = sysinfo::Pid::from_u32(*pid);
        let mut sys = sysinfo::System::new();
        sys.refresh_processes(sysinfo::ProcessesToUpdate::Some(&[pid]), true);
        sys.process(pid).is_some_and(|p| p.name().to_string_lossy().to_lowercase().contains("java"))
    });
    Err(match left_over {
        Some(pid) => format!("This server is still running from before Cinder was last closed (process {pid}). Join it and use /stop, or end that process in Task Manager."),
        None => format!("Port {port} is already in use, perhaps by another server. Stop that one, or pick another port in Settings. ({e})"),
    })
}

fn send(state: &AppState, id: &str, line: &str) -> Res<()> {
    let all = state.servers_running.lock().unwrap();
    let input = all.get(id).and_then(|r| r.input.as_ref()).ok_or("The server isn't running.")?;
    input.send(line.to_string()).map_err(|_| "The server's console is closed.".to_string())
}

/// Type a command into the console.
#[tauri::command]
pub async fn server_command(app: AppHandle, state: S<'_>, id: String, command: String) -> Res<()> {
    let line = command.trim().trim_start_matches('/').to_string();
    if line.is_empty() || line.contains(['\n', '\r']) {
        return Err("Type one command.".into());
    }
    if line.eq_ignore_ascii_case("stop") {
        return stop(&app, &state, &id);
    }
    let echo = LogLine { level: launcher_launch::Level::Unknown, text: format!("> {line}") };
    state.push_logs(&id, std::slice::from_ref(&echo));
    let _ = app.emit("game-log", LogEvent { id: &id, lines: vec![LogView::from(&echo)] });
    send(&state, &id, &line)
}

/// Ask the server to save and stop.
fn stop(app: &AppHandle, state: &AppState, id: &str) -> Res<()> {
    send(state, id, "stop")?;
    if let Some(r) = state.servers_running.lock().unwrap().get_mut(id) {
        r.phase = Phase::Stopping;
    }
    emit(app, state, id, None);
    Ok(())
}

#[tauri::command]
pub async fn server_stop(app: AppHandle, state: S<'_>, id: String) -> Res<()> {
    stop(&app, &state, &id)
}

/// End the process without saving.
#[tauri::command]
pub async fn server_kill(app: AppHandle, state: S<'_>, id: String) -> Res<()> {
    let kill = {
        let mut all = state.servers_running.lock().unwrap();
        let r = all.get_mut(&id).ok_or("The server isn't running.")?;
        r.phase = Phase::Stopping;
        r.kill.take()
    };
    emit(&app, &state, &id, None);
    kill.and_then(|k| k.send(()).ok()).ok_or_else(|| "The server is already being ended.".into())
}

/// The window was asked to close while servers run: stop them all, then quit.
#[tauri::command]
pub async fn servers_stop_and_quit(app: AppHandle, state: S<'_>) -> Res<()> {
    let ids: Vec<String> = state.servers_running.lock().unwrap().keys().cloned().collect();
    for id in &ids {
        // One that is still being prepared has no process to stop.
        let _ = stop(&app, &state, id);
    }
    for _ in 0..480 {
        let busy = state.servers_running.lock().unwrap().values().any(|r| r.input.is_some());
        if !busy {
            app.exit(0);
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    Err("A server is taking very long to stop. Force it to stop on its page, or wait.".into())
}

pub fn any_running(state: &AppState) -> bool {
    !state.servers_running.lock().unwrap().is_empty()
}

// ---- players --------------------------------------------------------------

#[derive(Serialize)]
pub struct PlayersView {
    online: Vec<String>,
    #[serde(flatten)]
    lists: Lists,
}

#[tauri::command]
pub async fn server_players(state: S<'_>, id: String) -> Res<PlayersView> {
    let inst = server(&state, &id).await?;
    Ok(PlayersView { online: state_of(&state, &id, None).players, lists: players::lists(&inst.game_dir()) })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlayerAction {
    Allow,
    Disallow,
    Op,
    Deop,
    Ban,
    Pardon,
    Kick,
}

/// Change a player list: through the console while the server runs (it keeps
/// the lists in memory), else in its files.
#[tauri::command]
pub async fn server_player(state: S<'_>, id: String, action: PlayerAction, name: String) -> Res<()> {
    use PlayerAction::*;
    let name = name.trim().to_string();
    players::check_name(&name).map_err(s)?;
    let inst = server(&state, &id).await?;
    if is_running(&state, &id) {
        if let (Some(bedrock), Allow | Disallow) = (name.strip_prefix('.'), action) {
            // Bedrock accounts have ids of their own, which Floodgate knows.
            return send(&state, &id, &format!("fwhitelist {} {bedrock}", if action == Allow { "add" } else { "remove" }));
        }
        let verb = match action {
            Allow => "whitelist add",
            Disallow => "whitelist remove",
            Op => "op",
            Deop => "deop",
            Ban => "ban",
            Pardon => "pardon",
            Kick => "kick",
        };
        return send(&state, &id, &format!("{verb} {name}"));
    }
    let (list, add) = match action {
        Allow => (List::Whitelist, true),
        Disallow => (List::Whitelist, false),
        Op => (List::Ops, true),
        Deop => (List::Ops, false),
        Ban => (List::Banned, true),
        Pardon => (List::Banned, false),
        Kick => return Err("The server isn't running.".into()),
    };
    let dir = inst.game_dir();
    if !add {
        return players::remove(&dir, list, &name).map_err(s);
    }
    if name.starts_with('.') {
        return Err("Start the server first. Bedrock players can only be added while it runs.".into());
    }
    let online = properties(&inst)?.get("online-mode") != Some("false");
    let (name, uuid) = if online {
        lookup(&name).await?
    } else {
        let p = Session::offline(&name).map_err(s)?;
        (p.name, p.uuid)
    };
    players::add(&dir, list, &name, &uuid, &timestamp()).map_err(s)
}

/// A player's exact name and id, from Mojang.
async fn lookup(name: &str) -> Res<(String, String)> {
    #[derive(Deserialize)]
    struct Profile {
        id: String,
        name: String,
    }
    let url = format!("https://api.minecraftservices.com/minecraft/profile/lookup/name/{name}");
    let r = launcher_providers::http_client().get(url).send().await.map_err(|e| format!("Couldn't look up {name}: {e}"))?;
    if r.status() == reqwest::StatusCode::NOT_FOUND {
        return Err(format!("There is no Minecraft player called {name}."));
    }
    let p: Profile = r.error_for_status().map_err(|e| format!("Couldn't look up {name}: {e}"))?.json().await.map_err(s)?;
    Ok((p.name, p.id))
}

fn timestamp() -> String {
    // "2026-12-23_10-00-00" → the format the server writes.
    let t = launcher_saves::stamp(game::now());
    match t.split_once('_') {
        Some((d, c)) => format!("{d} {} +0000", c.replace('-', ":")),
        None => t,
    }
}

// ---- world ----------------------------------------------------------------

#[tauri::command]
pub async fn server_backups(state: S<'_>, id: String) -> Res<Vec<Backup>> {
    let inst = server(&state, &id).await?;
    blocking(move || {
        let w = properties(&inst)?.world().map_err(s)?;
        Ok(launcher_saves::list_backups(&inst.dir.join("backups"), Some(&w)))
    })
    .await
}

/// Back up the world. A running server first writes everything to disk and
/// holds off saving until the copy is done.
#[tauri::command]
pub async fn server_backup(state: S<'_>, id: String) -> Res<Backup> {
    let inst = server(&state, &id).await?;
    let phase = state.servers_running.lock().unwrap().get(&id).map(|r| r.phase);
    let run = move || {
        let w = properties(&inst)?.world().map_err(s)?;
        launcher_saves::backup_world_in(&inst.game_dir(), &w, &inst.dir.join("backups")).map_err(s)
    };
    match phase {
        None | Some(Phase::Preparing) => blocking(run).await,
        Some(Phase::Running) => {
            let mut saves = state.servers_running.lock().unwrap().get(&id).ok_or("The server just stopped.")?.saves.subscribe();
            saves.mark_unchanged();
            send(&state, &id, "save-off")?;
            let r = async {
                send(&state, &id, "save-all flush")?;
                tokio::time::timeout(Duration::from_secs(120), saves.changed())
                    .await
                    .map_err(|_| "The server didn't finish saving within 2 minutes, so no backup was made.")?
                    .map_err(|_| "The server stopped before it was saved.")?;
                blocking(run).await
            }
            .await;
            let _ = send(&state, &id, "save-on");
            r
        }
        Some(_) => Err("Wait until the server has started or stopped.".into()),
    }
}

#[tauri::command]
pub async fn server_restore(app: AppHandle, state: S<'_>, id: String, file: String) -> Res<Option<Backup>> {
    not_running(&state, &id, "restore a backup")?;
    let inst = server(&state, &id).await?;
    let r = blocking(move || {
        let w = properties(&inst)?.world().map_err(s)?;
        launcher_saves::restore_backup_in(&inst.game_dir(), &inst.dir.join("backups"), &w, &file).map_err(s)
    })
    .await;
    let _ = app.emit("instances-changed", ());
    r
}

#[tauri::command]
pub async fn server_backup_delete(state: S<'_>, id: String, file: String) -> Res<()> {
    let inst = server(&state, &id).await?;
    blocking(move || {
        let w = properties(&inst)?.world().map_err(s)?;
        launcher_saves::delete_backup(&inst.dir.join("backups"), &w, &file).map_err(s)
    })
    .await
}

/// Back up the world, then remove it so the next start makes a new one.
#[tauri::command]
pub async fn server_new_world(app: AppHandle, state: S<'_>, id: String, seed: String) -> Res<Backup> {
    not_running(&state, &id, "start a new world")?;
    let inst = server(&state, &id).await?;
    let r = blocking(move || {
        let mut p = properties(&inst)?;
        let w = p.world().map_err(s)?;
        let game = inst.game_dir();
        let dir: &Path = &game.join(&w);
        if launcher_saves::world_at(dir).is_none() {
            return Err("There is no world to replace yet.".into());
        }
        let b = launcher_saves::backup_world_in(&game, &w, &inst.dir.join("backups")).map_err(s)?;
        p.set("level-seed", seed.trim());
        p.save(&game.join(PROPERTIES)).map_err(s)?;
        std::fs::remove_dir_all(dir).map_err(s)?;
        Ok(b)
    })
    .await;
    let _ = app.emit("instances-changed", ());
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_versions_get_numbers() {
        let new = BTreeMap::from([("gamemode".into(), "creative".into()), ("difficulty".into(), "hard".into()), ("level-name".into(), "../x".into())]);
        for (game, mode, diff) in [("1.12.2", "1", "3"), ("1.8", "1", "3"), ("1.14", "creative", "hard"), ("1.21.1", "creative", "hard"), ("26.4.1", "creative", "hard")] {
            let mut p = Properties::default();
            set_properties(&mut p, &new, game).unwrap();
            assert_eq!((p.get("gamemode"), p.get("difficulty")), (Some(mode), Some(diff)), "{game}");
            assert_eq!(p.world().unwrap(), "world");
        }
        assert!(set_properties(&mut Properties::default(), &BTreeMap::from([("server-port".into(), "80".into())]), "1.21").is_err());
    }

    #[test]
    fn ban_dates() {
        let t = timestamp();
        assert!(t.len() == 25 && t.ends_with(" +0000") && t.as_bytes()[13] == b':', "{t}");
    }
}
