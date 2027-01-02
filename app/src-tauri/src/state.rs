use crate::settings::Settings;
use crate::tasks::Tasks;
use launcher_auth::{Accounts, KeyringStore, KEYRING_SERVICE};
use launcher_download::{Engine, EngineConfig, VerifyExisting};
use launcher_instance::InstanceManager;
use launcher_launch::LogLine;
use launcher_mc::{Environment, Installer, Layout, VersionManifest};
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::oneshot;

pub const LOG_CAPACITY: usize = 5000;

pub struct RunningGame {
    pub started_at: u64,
    pub stop: Option<oneshot::Sender<()>>,
}

pub struct AppState {
    pub layout: Layout,
    /// Where `location.json` lives; `None` when LAUNCHER_DATA_DIR decides.
    pub default_root: Option<PathBuf>,
    /// The data folder is being moved: nothing may be started.
    pub moving: std::sync::atomic::AtomicBool,
    pub env: Environment,
    pub engine: Engine,
    pub installer: Installer,
    pub loaders: launcher_loaders::Loaders,
    pub providers: launcher_providers::Providers,
    pub cf_key_loaded: tokio::sync::OnceCell<()>,
    /// Discover categories, "provider:kind" -> list (fetched once per session).
    pub categories: std::sync::Mutex<std::collections::HashMap<String, Vec<launcher_providers::Category>>>,
    /// What popular packs contain, for "Goes well with your mods".
    pub pack_mods: launcher_mods::PackMods,
    pub instances: Arc<InstanceManager>,
    /// Local servers, stored the same way in their own folder.
    pub servers: Arc<InstanceManager>,
    pub servers_running: Mutex<HashMap<String, crate::servers::RunningServer>>,
    /// One server is installed at a time.
    pub server_installs: tokio::sync::Mutex<()>,
    pub accounts: Arc<Accounts>,
    pub skins: launcher_auth::SkinLibrary,
    pub settings: Mutex<Settings>,
    pub settings_path: PathBuf,
    pub tasks: Tasks,
    pub running: Mutex<HashMap<String, RunningGame>>,
    pub logs: Mutex<HashMap<String, VecDeque<LogLine>>>,
    pub manifest: tokio::sync::Mutex<Option<(Instant, VersionManifest)>>,
    pub started: Instant,
    pub ready_ms: Mutex<Option<u64>>,
}

impl AppState {
    pub fn new(started: Instant) -> Result<Self, String> {
        let (layout, default_root) = match std::env::var_os("LAUNCHER_DATA_DIR") {
            Some(d) => (Layout::new(std::path::absolute(PathBuf::from(d)).map_err(|e| e.to_string())?), None),
            None => {
                let default = Layout::platform_default().ok_or("cannot determine the data directory")?.root().to_path_buf();
                (Layout::new(crate::data_folder::locate(&default)?), Some(default))
            }
        };
        let settings_path = layout.root().join("settings.json");
        let settings = Settings::load(&settings_path).sanitized();
        let engine = Engine::new(EngineConfig {
            max_concurrent: settings.max_concurrent_downloads,
            // Launch-time checks use sizes; "Repair" runs a full hash check.
            verify_existing: VerifyExisting::Size,
            ..Default::default()
        })
        .map_err(|e| e.to_string())?;
        engine.set_speed_limit(settings.speed_limit_kbps as u64 * 1024);
        let env = Environment::current();
        let installer = Installer::new(engine.clone(), layout.clone(), env.clone());
        let instances = InstanceManager::open(layout.instances(), &layout.root().join("launcher.db"))
            .map_err(|e| e.to_string())?;
        let servers = InstanceManager::open(layout.root().join("servers"), &layout.root().join("servers.db")).map_err(|e| e.to_string())?;
        let http = reqwest::Client::builder()
            .user_agent(concat!("cinder-launcher/", env!("CARGO_PKG_VERSION")))
            .timeout(Duration::from_secs(30))
            .build()
            .map_err(|e| e.to_string())?;
        let accounts = Accounts::new(layout.root().join("accounts.json"), Arc::new(KeyringStore::new(KEYRING_SERVICE)), http);
        let skins = launcher_auth::SkinLibrary::new(layout.root().join("skins"));
        let loaders = launcher_loaders::Loaders::new(engine.clone(), installer.clone());
        let pack_mods = launcher_mods::PackMods::new(layout.meta().join("pack-mods"));
        Ok(Self {
            layout,
            default_root,
            moving: Default::default(),
            env,
            engine,
            loaders,
            providers: launcher_providers::Providers::new(None),
            cf_key_loaded: tokio::sync::OnceCell::new(),
            categories: Default::default(),
            pack_mods,
            installer,
            instances: Arc::new(instances),
            servers: Arc::new(servers),
            servers_running: Default::default(),
            server_installs: Default::default(),
            accounts: Arc::new(accounts),
            skins,
            settings: Mutex::new(settings),
            settings_path,
            tasks: Tasks::default(),
            running: Mutex::new(HashMap::new()),
            logs: Mutex::new(HashMap::new()),
            manifest: tokio::sync::Mutex::new(None),
            started,
            ready_ms: Mutex::new(None),
        })
    }

    /// Version manifest, refreshed at most every 10 minutes.
    pub async fn manifest(&self) -> Result<VersionManifest, String> {
        let mut cache = self.manifest.lock().await;
        if let Some((at, m)) = cache.as_ref() {
            if at.elapsed() < Duration::from_secs(600) {
                return Ok(m.clone());
            }
        }
        let m = self.installer.manifest().await.map_err(|e| e.to_string())?;
        *cache = Some((Instant::now(), m.clone()));
        Ok(m)
    }

    pub fn push_logs(&self, id: &str, lines: &[LogLine]) {
        let mut logs = self.logs.lock().unwrap();
        let buf = logs.entry(id.to_string()).or_default();
        for l in lines {
            if buf.len() == LOG_CAPACITY {
                buf.pop_front();
            }
            buf.push_back(l.clone());
        }
    }
}
