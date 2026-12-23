//! Turn an installed version into a running game: natives, classpath,
//! arguments, legacy assets, process supervision and logs.

mod args;
mod legacy_assets;
pub mod logs;
mod natives;
mod process;
mod session;

pub use logs::{Level, LogLine};
pub use process::GameProcess;
pub use session::{InvalidName, Session, UserType};

use launcher_mc::rules::Environment;
use launcher_mc::{Installed, Layout};
use natives::NativeJar;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use tokio::sync::mpsc;

#[derive(Debug, thiserror::Error)]
pub enum LaunchError {
    #[error("I/O error at {}: {source}", path.display())]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("cannot read jar {}: {reason}", path.display())]
    Zip { path: PathBuf, reason: String },
    #[error("missing file {} (run install/repair first)", .0.display())]
    MissingFile(PathBuf),
    #[error("version '{0}' has no main class")]
    NoMainClass(String),
    #[error("failed to start Java at {}: {reason}", java.display())]
    Spawn { java: PathBuf, reason: String },
}

impl LaunchError {
    pub(crate) fn io(path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        Self::Io { path: path.into(), source }
    }
}

#[derive(Clone, Debug)]
pub struct LaunchOptions {
    pub game_dir: PathBuf,
    pub java: PathBuf,
    pub min_memory_mb: Option<u32>,
    pub max_memory_mb: Option<u32>,
    pub extra_jvm_args: Vec<String>,
    pub resolution: Option<(u32, u32)>,
    /// Start in fullscreen (`--fullscreen`).
    pub fullscreen: bool,
    /// Program (and its arguments) to run Java through, e.g. `prime-run`.
    pub wrapper: Vec<String>,
    /// Extra environment variables for the game process.
    pub env: Vec<(String, String)>,
    pub session: Session,
    /// Join this server (host, port) once the game has started.
    pub join: Option<(String, u16)>,
    pub launcher_name: String,
    pub launcher_version: String,
}

/// Split a command line into words: whitespace separates, double or single
/// quotes group (no other escapes). Used for wrapper commands.
pub fn split_command(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut started = false;
    for c in line.chars() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), c) => cur.push(c),
            (None, '"' | '\'') => {
                quote = Some(c);
                started = true;
            }
            (None, c) if c.is_whitespace() => {
                if started || !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                    started = false;
                }
            }
            (None, c) => cur.push(c),
        }
    }
    if started || !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// `KEY=VALUE` lines (blank lines and `#` comments ignored).
pub fn parse_env(text: &str) -> Vec<(String, String)> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
        .filter(|(k, _)| !k.is_empty() && !k.contains(char::is_whitespace))
        .collect()
}

/// A fully resolved command line.
#[derive(Clone, Debug)]
pub struct LaunchCommand {
    pub java: PathBuf,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    /// Runs Java: `wrapper[0] wrapper[1..] java args...`.
    pub wrapper: Vec<String>,
    pub env: Vec<(String, String)>,
    secrets: Vec<String>,
}

impl LaunchCommand {
    /// Any other Java program, such as a dedicated server.
    pub fn new(java: PathBuf, args: Vec<String>, cwd: PathBuf) -> Self {
        Self { java, args, cwd, wrapper: vec![], env: vec![], secrets: vec![] }
    }

    /// The command line with access tokens replaced, safe to log or show.
    pub fn redacted(&self) -> Vec<String> {
        self.args
            .iter()
            .map(|a| {
                let mut a = a.clone();
                for s in &self.secrets {
                    a = a.replace(s.as_str(), "<redacted>");
                }
                a
            })
            .collect()
    }

    /// Start the game. Output goes to `log_path` and, decoded, to `sink`.
    pub fn spawn(&self, log_path: &Path, sink: Option<mpsc::UnboundedSender<LogLine>>) -> Result<GameProcess, LaunchError> {
        process::spawn(self, log_path, sink, false)
    }

    /// Like [`spawn`](Self::spawn), but keep the program's input open for
    /// [`GameProcess::take_stdin`].
    pub fn spawn_with_console(&self, log_path: &Path, sink: Option<mpsc::UnboundedSender<LogLine>>) -> Result<GameProcess, LaunchError> {
        process::spawn(self, log_path, sink, true)
    }
}

const CP_SEP: &str = if cfg!(windows) { ";" } else { ":" };

/// Build the launch command. Extracts natives and lays out legacy assets as a side effect.
pub async fn prepare(
    layout: &Layout,
    env: &Environment,
    installed: &Installed,
    opts: &LaunchOptions,
) -> Result<LaunchCommand, LaunchError> {
    // The game runs with the game dir as cwd, so every path must be absolute.
    let abs = |p: &Path| std::path::absolute(p).map_err(|e| LaunchError::io(p, e));
    let layout = &Layout::new(abs(layout.root())?);
    let opts = &LaunchOptions { game_dir: abs(&opts.game_dir)?, java: abs(&opts.java)?, ..opts.clone() };
    let version = &installed.version;
    let main_class = version
        .main_class
        .clone()
        .ok_or_else(|| LaunchError::NoMainClass(version.id.clone()))?;

    let mut env = env.clone();
    env.features.insert("has_custom_resolution".into(), opts.resolution.is_some());
    env.features.insert("is_quick_play_multiplayer".into(), opts.join.is_some());

    // Classpath + natives.
    let libraries = version.resolve_libraries(&env);
    let mut classpath = Vec::new();
    let mut seen = HashSet::new();
    let mut native_jars = Vec::new();
    for lib in &libraries {
        let path = layout.library(&lib.path);
        if !path.is_file() {
            return Err(LaunchError::MissingFile(path));
        }
        let arch_ok = lib
            .coord
            .classifier
            .as_deref()
            .is_none_or(|c| natives::classifier_matches(c, &env.arch));
        if lib.native && arch_ok {
            native_jars.push(NativeJar { path: path.clone(), exclude: lib.extract_exclude.clone() });
        }
        if seen.insert(path.clone()) {
            classpath.push(path);
        }
    }
    let client = layout.client_jar(&version.id);
    if !client.is_file() {
        return Err(LaunchError::MissingFile(client));
    }
    classpath.push(client);

    tokio::fs::create_dir_all(&opts.game_dir)
        .await
        .map_err(|e| LaunchError::io(&opts.game_dir, e))?;
    let natives_dir = layout.root().join("natives").join(&version.id);
    let game_assets = {
        let (layout2, natives_dir2, game_dir) = (layout.clone(), natives_dir.clone(), opts.game_dir.clone());
        let arch = env.arch.clone();
        let (index_id, index) = (installed.asset_index_id.clone(), installed.asset_index.clone());
        tokio::task::spawn_blocking(move || -> Result<Option<PathBuf>, LaunchError> {
            natives::extract_natives(&native_jars, &natives_dir2, &arch)?;
            legacy_assets::prepare_legacy_assets(&layout2, &index_id, &index, &game_dir)
        })
        .await
        .map_err(|e| LaunchError::io(&natives_dir, std::io::Error::other(e)))??
    };

    let s = &opts.session;
    let path_str = |p: &Path| p.to_string_lossy().into_owned();
    let classpath_str = classpath.iter().map(|p| path_str(p)).collect::<Vec<_>>().join(CP_SEP);
    let (width, height) = opts.resolution.unwrap_or((854, 480));
    let vars: HashMap<&str, String> = HashMap::from([
        ("auth_player_name", s.name.clone()),
        ("profile_name", s.name.clone()),
        ("auth_uuid", s.uuid.clone()),
        ("auth_access_token", s.access_token.clone()),
        (
            "auth_session",
            match s.user_type {
                UserType::Msa => format!("token:{}:{}", s.access_token, s.uuid),
                UserType::Offline => "-".into(),
            },
        ),
        ("auth_xuid", s.xuid.clone().unwrap_or_default()),
        ("clientid", String::new()),
        ("user_type", s.user_type_str().into()),
        ("user_properties", "{}".into()),
        ("version_name", version.id.clone()),
        ("version_type", version.kind.clone().unwrap_or_else(|| "release".into())),
        ("game_directory", path_str(&opts.game_dir)),
        ("assets_root", path_str(&layout.assets())),
        ("assets_index_name", installed.asset_index_id.clone()),
        ("game_assets", path_str(game_assets.as_deref().unwrap_or(&layout.assets()))),
        ("natives_directory", path_str(&natives_dir)),
        ("library_directory", path_str(&layout.libraries())),
        ("classpath", classpath_str),
        ("classpath_separator", CP_SEP.into()),
        ("launcher_name", opts.launcher_name.clone()),
        ("launcher_version", opts.launcher_version.clone()),
        ("resolution_width", width.to_string()),
        ("resolution_height", height.to_string()),
        ("quickPlayMultiplayer", opts.join.as_ref().map(|(h, p)| format!("{h}:{p}")).unwrap_or_default()),
    ]);

    // JVM arguments.
    let mut out = Vec::new();
    if let Some(min) = opts.min_memory_mb {
        out.push(format!("-Xms{min}M"));
    }
    if let Some(max) = opts.max_memory_mb {
        out.push(format!("-Xmx{max}M"));
    }
    out.extend(opts.extra_jvm_args.iter().cloned());
    match version.arguments.as_ref().filter(|a| !a.jvm.is_empty()) {
        Some(a) => out.extend(args::expand(&a.jvm, &env, &vars)),
        None => {
            if env.os_name == "windows" {
                out.push("-XX:HeapDumpPath=MojangTricksIntelDriversForPerformance_javaw.exe_minecraft.exe.heapdump".into());
            }
            if env.os_name == "osx" {
                out.push("-XstartOnFirstThread".into());
            }
            out.push(args::substitute("-Djava.library.path=${natives_directory}", &vars));
            out.push("-cp".into());
            out.push(vars["classpath"].clone());
        }
    }
    if let Some(cfg) = version.logging.as_ref().and_then(|l| l.client.as_ref()) {
        let file = layout.log_config(&cfg.file.id);
        if file.is_file() {
            out.push(cfg.argument.replace("${path}", &path_str(&file)));
        }
    }
    out.push(main_class);

    // Game arguments.
    let mut game = match (&version.arguments, &version.minecraft_arguments) {
        (Some(a), _) if !a.game.is_empty() => args::expand(&a.game, &env, &vars),
        (_, Some(legacy)) => args::expand_legacy(legacy, &vars),
        _ => Vec::new(),
    };
    if version.arguments.is_none() {
        if let Some((w, h)) = opts.resolution {
            game.extend(["--width".into(), w.to_string(), "--height".into(), h.to_string()]);
        }
    }
    // Before 1.20 there is no quick play, but every version takes these two.
    if let Some((host, port)) = opts.join.as_ref().filter(|_| !game.iter().any(|a| a == "--quickPlayMultiplayer")) {
        game.extend(["--server".into(), host.clone(), "--port".into(), port.to_string()]);
    }
    if opts.fullscreen && !game.iter().any(|a| a == "--fullscreen") {
        game.push("--fullscreen".into());
    }
    out.extend(args::drop_empty_flag_values(game));

    let mut secrets = vec![];
    if s.access_token.len() > 4 {
        secrets.push(s.access_token.clone());
    }
    Ok(LaunchCommand {
        java: opts.java.clone(),
        args: out,
        cwd: opts.game_dir.clone(),
        wrapper: opts.wrapper.clone(),
        env: opts.env.clone(),
        secrets,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_and_env() {
        assert_eq!(split_command(r#"  prime-run "C:\Program Files\x.exe" -a '' "#), ["prime-run", r"C:\Program Files\x.exe", "-a", ""]);
        assert_eq!(parse_env("A=1\n# c\n\nB = two words\nbad line\n=x"), [("A".into(), "1".into()), ("B".into(), "two words".into())]);
    }
}
