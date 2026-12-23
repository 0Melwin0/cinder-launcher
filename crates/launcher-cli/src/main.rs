//! `launcher-cli`: drives the core without a UI.
//!
//!   launcher-cli versions [--snapshots]
//!   launcher-cli install <version|latest-release> [--fast-verify]
//!   launcher-cli java list
//!   launcher-cli java install <component>
//!   launcher-cli account login [--client-id ID] | list | default <name> | remove <name>
//!   launcher-cli launch <version> [--account NAME | --offline NAME] [--memory MB] [--java PATH] [--dry-run]

use launcher_mods::{Conflict, ContentManager, Target};
use launcher_providers::{ContentKind, Provider, Providers, SearchQuery};
use anyhow::{bail, Context};
use clap::{Parser, Subcommand};
use launcher_download::{Engine, EngineConfig, Progress, SpeedMeter, VerifyExisting};
use launcher_java::{probe, RuntimeManager};
use launcher_launch::{Level, LaunchOptions, Session};
use launcher_loaders::{LoaderKind, Loaders};
use launcher_mc::manifest::VersionKind;
use launcher_mc::{Environment, Installer, Layout};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Parser)]
#[command(name = "cinder", version, about = "Cinder Launcher command line: install, launch and manage Minecraft and its mods")]
struct Cli {
    /// Data directory (defaults to the platform location).
    #[arg(long, global = true)]
    data: Option<PathBuf>,
    /// Maximum concurrent downloads.
    #[arg(long, global = true, default_value_t = 32)]
    concurrency: usize,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// List available Minecraft versions.
    Versions {
        #[arg(long)]
        snapshots: bool,
    },
    /// Install, verify or repair a version, optionally with a mod loader.
    Install {
        version: String,
        /// Trust file sizes instead of hashing files that already exist.
        #[arg(long)]
        fast_verify: bool,
        #[command(flatten)]
        loader: LoaderArgs,
    },
    /// List mod loader versions for a Minecraft version.
    Loaders {
        /// fabric, quilt, forge or neoforge
        #[arg(value_parser = parse_loader)]
        loader: LoaderKind,
        game: String,
    },
    /// Search Modrinth/CurseForge and manage the mods in a game folder.
    Mods {
        #[command(subcommand)]
        cmd: ModsCmd,
    },
    /// Modpacks: read, install, update (keeping your changes) and export.
    Pack {
        #[command(subcommand)]
        cmd: PackCmd,
    },
    /// Worlds, backups and the server list of a game folder.
    Saves {
        #[command(subcommand)]
        cmd: SavesCmd,
    },
    /// Microsoft accounts.
    Account {
        #[command(subcommand)]
        cmd: AccountCmd,
    },
    /// Java runtimes.
    Java {
        #[command(subcommand)]
        cmd: JavaCmd,
    },
    /// Install (if needed) and launch a version, optionally with a mod loader.
    Launch {
        version: String,
        #[command(flatten)]
        loader: LoaderArgs,
        /// Signed-in account (name or UUID); defaults to the default account.
        #[arg(long, conflicts_with = "offline")]
        account: Option<String>,
        /// Offline player name (development use; the UI gates offline mode).
        #[arg(long)]
        offline: Option<String>,
        /// Game directory (default: <data>/instances/<version>).
        #[arg(long)]
        game_dir: Option<PathBuf>,
        /// Java executable (default: Mojang runtime the version asks for).
        #[arg(long)]
        java: Option<PathBuf>,
        /// Maximum heap in MiB.
        #[arg(long, default_value_t = 4096)]
        memory: u32,
        #[arg(long, value_parser = parse_resolution)]
        resolution: Option<(u32, u32)>,
        /// Print the command line instead of starting the game.
        #[arg(long)]
        dry_run: bool,
        /// Stop the game after this many seconds (for automated checks).
        #[arg(long)]
        kill_after: Option<u64>,
    },
}

#[derive(clap::Args)]
struct LoaderArgs {
    /// Mod loader: fabric, quilt, forge or neoforge.
    #[arg(long, value_parser = parse_loader)]
    loader: Option<LoaderKind>,
    /// Loader version (default: the recommended one for this Minecraft version).
    #[arg(long, requires = "loader")]
    loader_version: Option<String>,
    /// Re-fetch the loader and re-run its installer.
    #[arg(long, requires = "loader")]
    reinstall_loader: bool,
}

fn parse_loader(s: &str) -> Result<LoaderKind, String> {
    LoaderKind::parse(s).ok_or_else(|| format!("unknown loader '{s}' (fabric, quilt, forge, neoforge)"))
}

/// Java for a version: explicit, or the Mojang runtime it declares.
async fn java_for(
    layout: &Layout,
    engine: &Engine,
    installed: &launcher_mc::Installed,
    explicit: Option<PathBuf>,
    progress: Arc<Progress>,
) -> anyhow::Result<(PathBuf, String)> {
    let (component, required) = installed
        .version
        .java_version
        .as_ref()
        .map(|j| (j.component.clone(), j.major_version))
        .unwrap_or_else(|| ("jre-legacy".into(), 8));
    let java_path = match explicit {
        Some(p) => p,
        None => {
            let rm = RuntimeManager::new(engine.clone(), layout.runtimes(), layout.meta());
            rm.ensure(&component, progress).await?.java
        }
    };
    let java_info = probe(&java_path).await?;
    if java_info.major < required {
        bail!("{} needs Java {required}+, but {} is Java {}", installed.version.id, java_path.display(), java_info.major);
    }
    if java_info.major != required {
        eprintln!("warning: {} expects Java {required}, using Java {}", installed.version.id, java_info.major);
    }
    Ok((java_path, java_info.version))
}

/// Install `args.loader` on top of the installed vanilla version, if asked.
async fn apply_loader(
    engine: &Engine,
    installer: &Installer,
    vanilla: launcher_mc::Installed,
    java: &Path,
    args: &LoaderArgs,
    progress: Arc<Progress>,
) -> anyhow::Result<launcher_mc::Installed> {
    let Some(kind) = args.loader else { return Ok(vanilla) };
    let loaders = Loaders::new(engine.clone(), installer.clone());
    let game = vanilla.version.id.clone();
    let version = match &args.loader_version {
        Some(v) => v.clone(),
        None => loaders
            .versions(kind, &game)
            .await?
            .into_iter()
            .find(|v| v.recommended)
            .with_context(|| format!("{} has no release for Minecraft {game}", kind.name()))?
            .version,
    };
    let started = Instant::now();
    let req = launcher_loaders::LoaderRequest { kind, game: game.clone(), version: version.clone() };
    let installed = loaders.install(&req, &vanilla, java, args.reinstall_loader, progress).await?;
    eprintln!("{} {version} ready as {} in {:.2?}", kind.name(), installed.version.id, started.elapsed());
    Ok(installed)
}

#[derive(Subcommand)]
enum AccountCmd {
    /// Sign in with a Microsoft account (device code flow).
    Login {
        /// Another Azure application (client) ID instead of Cinder's own.
        #[arg(long, env = "LAUNCHER_MSA_CLIENT_ID")]
        client_id: Option<String>,
    },
    /// List signed-in accounts.
    List,
    /// Make an account the default for launching.
    Default { account: String },
    /// Sign out and delete stored tokens.
    Remove { account: String },
}

#[derive(Subcommand)]
enum JavaCmd {
    /// Find Java installations on this machine.
    List,
    /// Install a Mojang runtime, e.g. java-runtime-delta, jre-legacy.
    Install { component: String },
}

fn parse_resolution(s: &str) -> Result<(u32, u32), String> {
    let (w, h) = s.split_once('x').ok_or("use WIDTHxHEIGHT")?;
    Ok((w.parse().map_err(|_| "bad width")?, h.parse().map_err(|_| "bad height")?))
}

#[derive(Subcommand)]
enum ModsCmd {
    /// Search for mods, resource packs or shader packs.
    Search {
        query: String,
        #[command(flatten)]
        filter: ContentArgs,
        /// Results to show (max 50).
        #[arg(long, default_value_t = 10)]
        limit: u32,
    },
    /// List what is installed in a game folder.
    List {
        #[arg(long)]
        game_dir: PathBuf,
        /// The folder's loader, to warn about mods made for another one.
        #[arg(long)]
        loader: Option<String>,
    },
    /// Install a project (and its required dependencies) into a game folder.
    Add {
        /// Project slug or id.
        project: String,
        /// A specific version id (default: newest fitting release).
        #[arg(long)]
        version: Option<String>,
        #[arg(long)]
        game_dir: PathBuf,
        #[command(flatten)]
        filter: ContentArgs,
    },
    /// Remove a file (by file name, as `list` shows it).
    Remove {
        filename: String,
        #[arg(long)]
        game_dir: PathBuf,
        #[arg(long, default_value = "mod", value_parser = parse_kind)]
        kind: ContentKind,
    },
    /// Enable or disable a file.
    Toggle {
        filename: String,
        #[arg(long)]
        game_dir: PathBuf,
        #[arg(long, default_value = "mod", value_parser = parse_kind)]
        kind: ContentKind,
        #[arg(long)]
        off: bool,
    },
    /// Check for (and optionally install) updates.
    Update {
        #[arg(long)]
        game_dir: PathBuf,
        #[command(flatten)]
        filter: ContentArgs,
        /// Install the updates instead of only listing them.
        #[arg(long)]
        apply: bool,
    },
}

#[derive(Subcommand)]
enum PackCmd {
    /// Show what a pack file contains.
    Info { file: PathBuf },
    /// Install a pack into an instance folder (the game goes in <dir>/minecraft).
    /// SOURCE is a pack file, or a project slug/id with --provider.
    Install {
        source: String,
        #[arg(long)]
        dir: PathBuf,
        #[arg(long)]
        provider: Option<String>,
        #[arg(long)]
        version: Option<String>,
    },
    /// Show (and with --apply, make) the changes to update an installed pack.
    Update {
        #[arg(long)]
        dir: PathBuf,
        /// A pack file; default: the newest version from the pack's site.
        #[arg(long)]
        file: Option<PathBuf>,
        #[arg(long)]
        version: Option<String>,
        #[arg(long)]
        apply: bool,
    },
    /// Export an instance folder as a pack.
    Export {
        #[arg(long)]
        dir: PathBuf,
        #[arg(long)]
        out: PathBuf,
        /// modrinth or curseforge
        #[arg(long, default_value = "modrinth")]
        format: String,
        #[arg(long)]
        name: String,
        #[arg(long, default_value = "1.0.0")]
        version: String,
        #[arg(long)]
        game: String,
        /// e.g. fabric:0.16.10
        #[arg(long)]
        loader: Option<String>,
        /// Files or folders to bundle (repeatable), e.g. --include config
        #[arg(long)]
        include: Vec<String>,
    },
}

#[derive(Subcommand)]
enum SavesCmd {
    /// List worlds.
    Worlds {
        #[arg(long)]
        game_dir: PathBuf,
    },
    /// Back up a world (by folder name) into <game_dir>/../backups.
    Backup {
        world: String,
        #[arg(long)]
        game_dir: PathBuf,
    },
    /// List servers and ping them.
    Servers {
        #[arg(long)]
        game_dir: PathBuf,
    },
    /// Ask a server for its status.
    Ping { address: String },
}

#[derive(clap::Args)]
struct ContentArgs {
    /// modrinth or curseforge (CurseForge uses the key saved in the app, or LAUNCHER_CURSEFORGE_API_KEY).
    #[arg(long, default_value = "modrinth", value_parser = parse_provider)]
    provider: Provider,
    /// mod, resourcepack or shaderpack
    #[arg(long, default_value = "mod", value_parser = parse_kind)]
    kind: ContentKind,
    /// Minecraft version.
    #[arg(long)]
    game: Option<String>,
    /// fabric, quilt, forge or neoforge
    #[arg(long)]
    loader: Option<String>,
}

fn parse_provider(s: &str) -> Result<Provider, String> {
    Provider::parse(s).ok_or_else(|| "use modrinth or curseforge".into())
}

fn parse_kind(s: &str) -> Result<ContentKind, String> {
    ContentKind::parse(s).ok_or_else(|| "use mod, resourcepack or shaderpack".into())
}

/// The CurseForge key: the environment variable, else the one the app saved
/// in the system keyring.
fn providers() -> Providers {
    use launcher_auth::{KeyringStore, SecretStore, KEYRING_SERVICE};
    let key = std::env::var("LAUNCHER_CURSEFORGE_API_KEY")
        .ok()
        .filter(|k| !k.trim().is_empty())
        .or_else(|| KeyringStore::new(KEYRING_SERVICE).get("curseforge-api-key").ok().flatten());
    Providers::new(key)
}

/// An engine that also sends the CurseForge key to CurseForge's file servers.
fn content_engine(providers: &Providers, concurrency: usize, verify: VerifyExisting) -> anyhow::Result<Engine> {
    use launcher_providers::curseforge::{FILE_DOMAIN, KEY_HEADER};
    let engine = engine(concurrency, verify)?;
    engine.set_host_key(FILE_DOMAIN, KEY_HEADER, providers.curseforge.key().as_deref());
    Ok(engine)
}

/// `content.json` sits next to the game folder (where `instance.json` is).
fn content_manager(game_dir: &Path) -> ContentManager {
    let meta = game_dir.parent().unwrap_or(game_dir).join("content.json");
    ContentManager::new(game_dir, meta)
}

fn target_of(f: &ContentArgs) -> anyhow::Result<Target> {
    Ok(Target {
        game_version: f.game.clone().context("pass --game <minecraft version>")?,
        loader: f.loader.clone(),
    })
}

async fn mods_cmd(cmd: ModsCmd, concurrency: usize) -> anyhow::Result<()> {
    let providers = providers();
    match cmd {
        ModsCmd::Search { query, filter, limit } => {
            let page = providers
                .search(
                    filter.provider,
                    &SearchQuery {
                        text: query,
                        kind: filter.kind,
                        game_version: filter.game.clone(),
                        loader: filter.loader.clone(),
                        limit,
                        ..Default::default()
                    },
                )
                .await?;
            println!("{} results", page.total);
            for h in page.hits {
                println!("{:<28} {:>11} downloads  {}  — {}", h.slug, h.downloads, h.title, h.description);
            }
        }
        ModsCmd::List { game_dir, loader } => {
            let items = tokio::task::spawn_blocking(move || content_manager(&game_dir).list(loader.as_deref())).await??;
            for i in &items {
                let from = i.source.as_ref().map(|s| s.provider.name()).unwrap_or("local");
                println!(
                    "{} {:<12} {:<32} {:<20} {:<10} {}",
                    if i.enabled { "on " } else { "off" },
                    i.kind.folder(),
                    i.title,
                    i.version,
                    from,
                    i.filename
                );
                for w in &i.warnings {
                    println!("      ! {w}");
                }
            }
            println!("{} item(s)", items.len());
        }
        ModsCmd::Add { project, version, game_dir, filter } => {
            let target = target_of(&filter)?;
            let cm = content_manager(&game_dir);
            let installed = cm.list(target.loader.as_deref())?;
            let plan = launcher_mods::plan_install(&providers, &installed, &target, filter.provider, filter.kind, &project, version.as_deref()).await?;
            print_plan(&plan);
            if !plan.files.is_empty() {
                let names = apply_with_progress(&plan, &cm, concurrency).await?;
                println!("installed: {}", names.join(", "));
            }
        }
        ModsCmd::Remove { filename, game_dir, kind } => {
            content_manager(&game_dir).remove(kind, &filename)?;
            println!("removed {filename}");
        }
        ModsCmd::Toggle { filename, game_dir, kind, off } => {
            content_manager(&game_dir).set_enabled(kind, &filename, !off)?;
            println!("{filename} {}", if off { "disabled" } else { "enabled" });
        }
        ModsCmd::Update { game_dir, filter, apply } => {
            let target = target_of(&filter)?;
            let cm = content_manager(&game_dir);
            let items = cm.list(target.loader.as_deref())?;
            let updates = launcher_mods::check_updates(&providers, &cm, &items, &target).await?;
            if updates.is_empty() {
                println!("everything is up to date ({} item(s) checked)", items.len());
                return Ok(());
            }
            for u in &updates {
                println!("{:<32} {} -> {}  ({})", u.title, u.current, u.latest.version_number, u.provider.name());
            }
            if apply {
                let installed = cm.list(target.loader.as_deref())?;
                let mut plan = launcher_mods::InstallPlan::default();
                for u in &updates {
                    let p = launcher_mods::plan_install(&providers, &installed, &target, u.provider, u.kind, &u.project_id, Some(&u.latest.id)).await?;
                    plan.files.extend(p.files);
                    plan.conflicts.extend(p.conflicts);
                }
                print_plan(&plan);
                let names = apply_with_progress(&plan, &cm, concurrency).await?;
                println!("updated: {}", names.join(", "));
            }
        }
    }
    Ok(())
}

async fn with_progress<T>(f: impl std::future::Future<Output = T>, progress: Arc<Progress>) -> T {
    let reporter = tokio::spawn(report_progress(progress));
    let r = f.await;
    reporter.abort();
    eprintln!();
    r
}

fn print_pack(info: &launcher_modpacks::PackInfo) {
    let loader = info.loader.as_ref().map(|l| format!(" + {} {}", l.kind, l.version)).unwrap_or_default();
    println!("{} {} ({:?}) for Minecraft {}{loader}", info.name, info.version, info.format, info.game_version);
    let size: u64 = info.files.iter().map(|f| f.size).sum();
    println!("{} file(s) to download ({:.1} MiB), {} included file(s)", info.files.len(), size as f64 / 1048576.0, info.override_count);
    for m in &info.manual {
        println!("! {} must be downloaded by hand: {}", m.filename, m.page_url);
    }
    if let Some(mb) = info.memory_mb {
        println!("recommended memory: {mb} MB");
    }
    if !info.unresolved.is_empty() {
        println!("! {} CurseForge file(s) need an API key", info.unresolved.len());
    }
    for h in &info.foreign_hosts {
        println!("! files from {h}");
    }
    for s in &info.skipped {
        println!("- left out: {s}");
    }
}

async fn pack_cmd(cmd: PackCmd, concurrency: usize, layout: &Layout) -> anyhow::Result<()> {
    use launcher_modpacks::{PackFormat, PackLoader, PackLock, PackSource};
    let providers = providers();
    let engine = content_engine(&providers, concurrency, VerifyExisting::Size)?;
    let cache = layout.root().join("cache").join("packs");
    // A pack from a site: newest (or the given) version, downloaded to the cache.
    let fetch = |provider: Provider, project: String, version: Option<String>| {
        let (providers, engine, cache) = (&providers, &engine, cache.clone());
        async move {
            let versions = providers.versions(provider, &project, &Default::default()).await?;
            let v = match &version {
                Some(id) => versions.into_iter().find(|x| &x.id == id || &x.version_number == id).context("no such version")?,
                None => versions.into_iter().next().context("the pack has no versions")?,
            };
            let progress = Arc::new(Progress::new());
            let path = with_progress(launcher_modpacks::download_pack(&v, &cache, engine, progress.clone()), progress).await?;
            anyhow::Ok((path, v))
        }
    };
    match cmd {
        PackCmd::Info { file } => print_pack(&launcher_modpacks::read_pack(&file, &providers).await?),
        PackCmd::Install { source, dir, provider, version } => {
            let (path, src) = match provider {
                None => (PathBuf::from(&source), None),
                Some(p) => {
                    let provider = parse_provider(&p).map_err(anyhow::Error::msg)?;
                    let project = providers.project(provider, &source).await?;
                    let (path, v) = fetch(provider, project.id.clone(), version).await?;
                    let src = PackSource { provider, project_id: project.id, version_id: v.id, title: project.title, icon_url: project.icon_url };
                    (path, Some(src))
                }
            };
            let info = launcher_modpacks::read_pack(&path, &providers).await?;
            print_pack(&info);
            let started = Instant::now();
            let progress = Arc::new(Progress::new());
            let lock = with_progress(launcher_modpacks::install(&path, &info, &dir, &dir.join("minecraft"), src, &engine, progress.clone()), progress).await?;
            println!("installed {} file(s) and {} included file(s) in {:.1?}", lock.files.len(), lock.overrides.len(), started.elapsed());
        }
        PackCmd::Update { dir, file, version, apply } => {
            let lock = PackLock::load(&dir).context("no pack.json in that folder")?;
            let (path, source) = match file {
                Some(f) => (f, lock.source.clone().map(|s| PackSource { version_id: String::new(), ..s })),
                None => {
                    let src = lock.source.clone().context("the pack has no site; pass --file")?;
                    let (path, v) = fetch(src.provider, src.project_id.clone(), version).await?;
                    (path, Some(PackSource { version_id: v.id, ..src }))
                }
            };
            let info = launcher_modpacks::read_pack(&path, &providers).await?;
            let game = dir.join("minecraft");
            let plan = launcher_modpacks::plan_update(&lock, &info, &path, &game)?;
            println!("{} -> {}", plan.from_version, plan.to_version);
            for (label, list) in [("+", &plan.added), ("~", &plan.updated), ("-", &plan.removed), ("kept (changed by you)", &plan.kept_changed), ("config", &plan.configs_written), ("config kept (edited by you)", &plan.configs_kept)] {
                for f in list {
                    println!("{label} {f}");
                }
            }
            if apply {
                let progress = Arc::new(Progress::new());
                with_progress(launcher_modpacks::apply_update(&lock, &info, &path, &dir, &game, source, &engine, progress.clone()), progress).await?;
                println!("updated");
            }
        }
        PackCmd::Export { dir, out, format, name, version, game, loader, include } => {
            let format = match format.as_str() {
                "modrinth" => PackFormat::Modrinth,
                "curseforge" => PackFormat::CurseForge,
                _ => anyhow::bail!("use modrinth or curseforge"),
            };
            let loader = loader
                .map(|l| l.split_once(':').map(|(k, v)| PackLoader { kind: k.into(), version: v.into() }).context("use --loader kind:version"))
                .transpose()?;
            let game_dir = dir.join("minecraft");
            let items = content_manager(&game_dir).list(loader.as_ref().map(|l| l.kind.as_str()))?;
            let opts = launcher_modpacks::ExportOptions { format, name, version, summary: String::new(), author: String::new(), game_version: game, loader, include, memory_mb: None };
            let r = launcher_modpacks::export(&game_dir, &items, &opts, &providers, &out).await?;
            println!("wrote {} ({:.1} MiB): {} linked, {} bundled", r.path.display(), r.size as f64 / 1048576.0, r.linked, r.bundled.len());
            for b in &r.bundled {
                println!("  bundled {b}");
            }
        }
    }
    Ok(())
}

async fn saves_cmd(cmd: SavesCmd) -> anyhow::Result<()> {
    match cmd {
        SavesCmd::Worlds { game_dir } => {
            for w in launcher_saves::list_worlds(&game_dir) {
                println!("{:<24} {:<28} {:<10} {:<10} {:>8.1} MiB", w.folder, w.name, w.game_mode.unwrap_or_default(), w.version.unwrap_or_default(), w.size as f64 / 1048576.0);
            }
        }
        SavesCmd::Backup { world, game_dir } => {
            let backups = game_dir.parent().unwrap_or(&game_dir).join("backups");
            let b = launcher_saves::backup_world(&game_dir, &world, &backups)?;
            println!("{} ({:.1} MiB)", b.path.display(), b.size as f64 / 1048576.0);
        }
        SavesCmd::Servers { game_dir } => {
            for s in launcher_saves::list_servers(&game_dir)? {
                match launcher_saves::ping(&s.ip).await {
                    Ok(st) => println!("{:<24} {:<32} {}/{} {} {} ms", s.name, s.ip, st.online, st.max, st.version, st.latency_ms),
                    Err(e) => println!("{:<24} {:<32} {e}", s.name, s.ip),
                }
            }
        }
        SavesCmd::Ping { address } => {
            let st = launcher_saves::ping(&address).await?;
            println!("{}/{} online, {}, {} ms\n{}", st.online, st.max, st.version, st.latency_ms, st.motd);
        }
    }
    Ok(())
}

fn print_plan(plan: &launcher_mods::InstallPlan) {
    for f in &plan.files {
        match &f.required_by {
            Some(by) => println!("+ {} {} (required by {by})", f.title, f.version.version_number),
            None => println!("+ {} {}", f.title, f.version.version_number),
        }
    }
    for t in &plan.already_installed {
        println!("= {t} (already installed)");
    }
    for c in &plan.conflicts {
        match c {
            Conflict::Missing { title, required_by } => println!(
                "! no version of {title} fits this instance{}",
                required_by.as_ref().map(|b| format!(" (needed by {b})")).unwrap_or_default()
            ),
            Conflict::Incompatible { title, with } => println!("! {title} is incompatible with {with}"),
            Conflict::ManualDownload { title, filename, page_url, .. } => {
                println!("! {title}: the author only allows downloads from the website. Download {filename} from {page_url} into the mods folder.")
            }
        }
    }
}

async fn apply_with_progress(plan: &launcher_mods::InstallPlan, cm: &ContentManager, concurrency: usize) -> anyhow::Result<Vec<String>> {
    let progress = Arc::new(Progress::default());
    let reporter = tokio::spawn(report_progress(progress.clone()));
    let r = launcher_mods::apply(plan, cm, &content_engine(&providers(), concurrency, VerifyExisting::Hash)?, progress).await;
    reporter.abort();
    eprintln!();
    Ok(r?)
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "warn".into()),
        )
        .init();
    let cli = Cli::parse();
    let layout = match cli.data {
        Some(d) => Layout::new(d),
        None => {
            let default = Layout::platform_default().context("cannot determine data directory; pass --data")?;
            Layout::new(launcher_mc::location::resolve(default.root())?)
        }
    };

    match cli.cmd {
        Cmd::Versions { snapshots } => {
            let installer = Installer::new(engine(cli.concurrency, VerifyExisting::Hash)?, layout, Environment::current());
            let manifest = installer.manifest().await?;
            println!("latest release: {}  latest snapshot: {}", manifest.latest.release, manifest.latest.snapshot);
            for v in manifest.versions.iter().filter(|v| snapshots || v.kind == VersionKind::Release) {
                println!("{:<24} {:?}  {}", v.id, v.kind, &v.release_time[..10.min(v.release_time.len())]);
            }
        }
        Cmd::Loaders { loader, game } => {
            let installer = Installer::new(engine(cli.concurrency, VerifyExisting::Size)?, layout, Environment::current());
            let loaders = Loaders::new(engine(cli.concurrency, VerifyExisting::Size)?, installer);
            let list = loaders.versions(loader, &game).await?;
            if list.is_empty() {
                println!("{} has no release for Minecraft {game}", loader.name());
            }
            for v in list.iter().take(25) {
                let tag = if v.recommended { "  (recommended)" } else if !v.stable { "  (beta)" } else { "" };
                println!("{}{tag}", v.version);
            }
            if list.len() > 25 {
                println!("… {} more", list.len() - 25);
            }
        }
        Cmd::Install { version, fast_verify, loader } => {
            let verify = if fast_verify { VerifyExisting::Size } else { VerifyExisting::Hash };
            let engine = engine(cli.concurrency, verify)?;
            let installer = Installer::new(engine.clone(), layout.clone(), Environment::current());
            let progress = Arc::new(Progress::new());
            let reporter = tokio::spawn(report_progress(progress.clone()));
            let started = Instant::now();
            let result = async {
                let vanilla = installer.install(&version, progress.clone()).await?;
                if loader.loader.is_none() {
                    return Ok(vanilla);
                }
                let (java, _) = java_for(&layout, &engine, &vanilla, None, progress.clone()).await?;
                apply_loader(&engine, &installer, vanilla, &java, &loader, progress.clone()).await
            }
            .await;
            reporter.abort();
            let elapsed = started.elapsed();
            let snap = progress.snapshot();
            eprintln!();
            let summary = result?.summary;
            println!(
                "installed {} into {}\n  libraries: {}  assets: {}\n  downloaded: {}  already valid: {}\n  {:.1} MiB in {:.2?} ({:.1} MiB/s)",
                summary.version,
                layout.root().display(),
                summary.libraries,
                summary.assets,
                summary.downloaded,
                summary.skipped,
                snap.bytes as f64 / 1048576.0,
                elapsed,
                snap.bytes as f64 / 1048576.0 / elapsed.as_secs_f64().max(0.001),
            );
        }
        Cmd::Mods { cmd } => mods_cmd(cmd, cli.concurrency).await?,
        Cmd::Pack { cmd } => pack_cmd(cmd, cli.concurrency, &layout).await?,
        Cmd::Saves { cmd } => saves_cmd(cmd).await?,
        Cmd::Account { cmd } => {
            let accounts = accounts(&layout)?;
            match cmd {
                AccountCmd::Login { client_id } => {
                    let client_id = client_id.unwrap_or_default();
                    let acc = accounts
                        .add_with_device_code(launcher_auth::client_id_or_default(&client_id), |code| {
                            println!("{}", code.message);
                            println!("(code: {}  at {})  waiting...", code.user_code, code.verification_uri);
                        })
                        .await?;
                    println!(
                        "signed in as {} ({}){}",
                        acc.name,
                        acc.id,
                        if acc.owns_game_entitlement { "" } else { " — profile found, no store entitlement (Game Pass?)" }
                    );
                }
                AccountCmd::List => {
                    let default = accounts.default_account()?.map(|a| a.id);
                    let list = accounts.list()?;
                    if list.is_empty() {
                        println!("no accounts; run `account login`");
                    }
                    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_secs();
                    for a in list {
                        let mark = if Some(&a.id) == default.as_ref() { "*" } else { " " };
                        let token = if a.mc_token_expires_at > now {
                            format!("token valid {} min", (a.mc_token_expires_at - now) / 60)
                        } else {
                            "token expired (refreshed on launch)".into()
                        };
                        println!("{mark} {:<16} {}  {token}", a.name, a.id);
                    }
                }
                AccountCmd::Default { account } => {
                    accounts.set_default(&account)?;
                    println!("default account: {}", accounts.find(&account)?.name);
                }
                AccountCmd::Remove { account } => {
                    let a = accounts.remove(&account)?;
                    println!("removed {} and its stored tokens", a.name);
                }
            }
        }
        Cmd::Java { cmd: JavaCmd::List } => {
            let started = Instant::now();
            let found = launcher_java::discover(&[layout.runtimes()]).await;
            for j in &found {
                println!("Java {:<3} {:<14} {:<8} {:<28} {}", j.major, j.version, j.arch, j.vendor, j.path.display());
            }
            println!("{} found in {:.2?}", found.len(), started.elapsed());
        }
        Cmd::Java { cmd: JavaCmd::Install { component } } => {
            let rm = RuntimeManager::new(engine(cli.concurrency, VerifyExisting::Hash)?, layout.runtimes(), layout.meta());
            let progress = Arc::new(Progress::new());
            let reporter = tokio::spawn(report_progress(progress.clone()));
            let rt = rm.ensure(&component, progress).await;
            reporter.abort();
            eprintln!();
            let rt = rt?;
            let info = probe(&rt.java).await?;
            println!("{} {} -> {} (Java {}, {})", rt.component, rt.version, rt.java.display(), info.version, info.arch);
        }
        Cmd::Launch { version, loader, account, offline, game_dir, java, memory, resolution, dry_run, kill_after } => {
            let started = Instant::now();
            // Resolve the identity first: a sign-in problem should not wait for downloads.
            let session = match (offline, account) {
                (Some(name), _) => Session::offline(&name)?,
                (None, account) => {
                    let accounts = accounts(&layout)?;
                    let id = match account {
                        Some(a) => a,
                        None => accounts
                            .default_account()?
                            .context("no signed-in account; run `account login` or use --offline NAME")?
                            .id,
                    };
                    let s = accounts.session(&id).await?;
                    Session {
                        name: s.name,
                        uuid: s.id,
                        access_token: s.access_token,
                        xuid: None,
                        user_type: launcher_launch::UserType::Msa,
                    }
                }
            };
            let env = Environment::current();
            let engine = engine(cli.concurrency, VerifyExisting::Size)?;
            let installer = Installer::new(engine.clone(), layout.clone(), env.clone());
            let progress = Arc::new(Progress::new());
            let vanilla = installer.install(&version, progress.clone()).await?;
            let (java_path, java_version) = java_for(&layout, &engine, &vanilla, java, progress.clone()).await?;
            let installed = apply_loader(&engine, &installer, vanilla, &java_path, &loader, progress.clone()).await?;
            let after_install = started.elapsed();

            let game_dir = game_dir.unwrap_or_else(|| layout.instances().join(&installed.version.id));
            let opts = LaunchOptions {
                join: None,
                game_dir: game_dir.clone(),
                java: java_path,
                min_memory_mb: Some(512),
                max_memory_mb: Some(memory),
                extra_jvm_args: vec![],
                resolution,
                fullscreen: false,
                wrapper: vec![],
                env: vec![],
                session,
                launcher_name: "cinder-launcher".into(),
                launcher_version: env!("CARGO_PKG_VERSION").into(),
            };
            let cmd = launcher_launch::prepare(&layout, &env, &installed, &opts).await?;
            println!(
                "prepared {} with Java {} in {:.2?} (verify {:.2?})",
                installed.version.id,
                java_version,
                started.elapsed(),
                after_install
            );
            if dry_run {
                println!("cwd: {}\n{}", cmd.cwd.display(), cmd.java.display());
                for a in cmd.redacted() {
                    println!("  {a}");
                }
                return Ok(());
            }

            let log_path = game_dir
                .join("logs")
                .join(format!("launcher-{}.log", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_secs()));
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
            let mut game = cmd.spawn(&log_path, Some(tx))?;
            println!("started pid {:?}, log: {}", game.pid, log_path.display());
            let printer = tokio::spawn(async move {
                while let Some(line) = rx.recv().await {
                    if line.level >= Level::Warn && line.level != Level::Unknown {
                        eprintln!("{}", line.text);
                    } else {
                        println!("{}", line.text);
                    }
                }
            });
            if let Some(secs) = kill_after {
                tokio::select! {
                    _ = tokio::time::sleep(Duration::from_secs(secs)) => {
                        println!("--kill-after reached, stopping game");
                        game.kill().await?;
                    }
                    _ = tokio::signal::ctrl_c() => { game.kill().await?; }
                }
            }
            let status = game.wait().await?;
            let _ = printer.await;
            println!("game exited: {status}");
            if !status.success() && kill_after.is_none() {
                bail!("game exited abnormally; see {}", log_path.display());
            }
        }
    }
    Ok(())
}

fn accounts(layout: &Layout) -> anyhow::Result<launcher_auth::Accounts> {
    let http = reqwest::Client::builder()
        .user_agent(concat!("cinder-launcher/", env!("CARGO_PKG_VERSION")))
        .timeout(Duration::from_secs(30))
        .build()?;
    Ok(launcher_auth::Accounts::new(
        layout.root().join("accounts.json"),
        Arc::new(launcher_auth::KeyringStore::new(launcher_auth::KEYRING_SERVICE)),
        http,
    ))
}

fn engine(concurrency: usize, verify: VerifyExisting) -> anyhow::Result<Engine> {
    Engine::new(EngineConfig {
        max_concurrent: concurrency,
        verify_existing: verify,
        ..Default::default()
    })
    .context("failed to create HTTP client")
}

async fn report_progress(progress: Arc<Progress>) {
    let mut meter = SpeedMeter::new(0);
    loop {
        tokio::time::sleep(Duration::from_millis(250)).await;
        let s = progress.snapshot();
        let speed = meter.sample(s.bytes);
        eprint!(
            "\r{:>5}/{:<5} files  {:>8.1} MiB  {:>6.1} MiB/s  failed {}   ",
            s.finished_files(),
            s.total_files,
            s.bytes as f64 / 1048576.0,
            speed / 1048576.0,
            s.failed_files
        );
    }
}
