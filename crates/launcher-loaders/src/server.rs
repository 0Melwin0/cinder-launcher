//! Dedicated servers: get the server files for a version and loader, and work
//! out how to start them.
//!
//! - Vanilla: Mojang's server jar, kept once in `versions/<id>/`.
//! - Fabric and Quilt: the same jar plus the loader's libraries, from the
//!   loader's server profile.
//! - Forge and NeoForge: their own installer in server mode, which fills the
//!   server's folder.

use crate::{fabric, forge, write_atomic, LoaderError, LoaderKind, Loaders};
use launcher_download::{Job, Progress};
use launcher_mc::{Environment, VersionJson};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

const MARKER: &str = ".cinder-server";
const CP_SEP: &str = if cfg!(windows) { ";" } else { ":" };

impl Loaders {
    /// The version's metadata, without installing the game.
    pub async fn game_version(&self, game: &str) -> Result<VersionJson, LoaderError> {
        let manifest = self.installer.manifest().await?;
        let entry = manifest.find(game).ok_or_else(|| LoaderError::Invalid(format!("unknown Minecraft version {game}")))?;
        Ok(self.installer.version_json(entry).await?)
    }

    /// Make `dir` ready to run a server, and return Java's arguments for it
    /// (without memory settings). Installed files are reused unless `force`.
    /// `dir` must be the working directory the server then runs in.
    pub async fn install_server(
        &self,
        version: &VersionJson,
        loader: Option<(LoaderKind, &str)>,
        dir: &Path,
        java: &Path,
        force: bool,
        progress: Arc<Progress>,
    ) -> Result<Vec<String>, LoaderError> {
        let abs = |p: &Path| std::path::absolute(p).map_err(|e| LoaderError::io(p, e));
        let (dir, java) = (&abs(dir)?, &abs(java)?);
        std::fs::create_dir_all(dir).map_err(|e| LoaderError::io(dir, e))?;
        if let Some((kind @ (LoaderKind::Forge | LoaderKind::NeoForge), v)) = loader {
            return self.forge_server(kind, &version.id, v, dir, java, force).await;
        }
        let jar = abs(&self.server_jar(version, force, progress.clone()).await?)?;
        match loader {
            None => Ok(vec!["-jar".into(), text(&jar), "nogui".into()]),
            Some((kind, v)) => self.fabric_server(kind, &version.id, v, &jar, progress).await,
        }
    }

    async fn server_jar(&self, version: &VersionJson, force: bool, progress: Arc<Progress>) -> Result<PathBuf, LoaderError> {
        let d = version
            .downloads
            .get("server")
            .ok_or_else(|| LoaderError::Invalid(format!("Mojang doesn't offer a server for Minecraft {}.", version.id)))?;
        let path = self.layout().version_dir(&version.id).join(format!("{}-server.jar", version.id));
        let mut job = Job::new(&d.url, &path).sha1(&d.sha1).size(d.size);
        if force {
            job = job.always_fetch();
        }
        self.download(vec![job], progress).await?;
        Ok(path)
    }

    async fn download(&self, jobs: Vec<Job>, progress: Arc<Progress>) -> Result<(), LoaderError> {
        let report = self.engine.download_all(jobs, progress).await;
        match report.failed.first() {
            Some((_, first)) => Err(LoaderError::Invalid(format!("{} server file(s) failed to download; first: {first}", report.failed.len()))),
            None => Ok(()),
        }
    }

    async fn fabric_server(&self, kind: LoaderKind, game: &str, v: &str, jar: &Path, progress: Arc<Progress>) -> Result<Vec<String>, LoaderError> {
        let enc = fabric::encode;
        let url = format!("{}/versions/loader/{}/{}/server/json", fabric::base(self, kind), enc(game), enc(v));
        let cache = self.layout().meta().join("loaders").join(format!("{}-server-{}-{}.json", kind.slug(), enc(game), enc(v)));
        let profile: VersionJson = match self.fetch_json(&url, &cache).await {
            Err(e) if e.is_not_found() => return Err(LoaderError::NotAvailable { loader: kind.name(), version: v.into(), game: game.into() }),
            r => r?,
        };
        let main = profile.main_class.clone().ok_or_else(|| LoaderError::Invalid(format!("{} server profile has no main class", kind.name())))?;
        let env = Environment::current();
        let libs = profile.resolve_libraries(&env);
        self.download(forge::layout_jobs(self.layout(), &libs), progress).await?;
        let mut cp = Vec::new();
        for l in &libs {
            let p = self.layout().library(&l.path);
            cp.push(text(&std::path::absolute(&p).map_err(|e| LoaderError::io(&p, e))?));
        }
        let mut args: Vec<String> = profile.arguments.iter().flat_map(|a| &a.jvm).flat_map(|a| a.values(&env)).map(str::to_string).collect();
        let property = if kind == LoaderKind::Quilt { "loader.gameJarPath" } else { "fabric.gameJarPath" };
        args.push(format!("-D{property}={}", text(jar)));
        args.extend(["-cp".into(), cp.join(CP_SEP), main, "nogui".into()]);
        Ok(args)
    }

    async fn forge_server(&self, kind: LoaderKind, game: &str, v: &str, dir: &Path, java: &Path, force: bool) -> Result<Vec<String>, LoaderError> {
        let wanted = format!("{} {game} {v}", kind.slug());
        let marker = dir.join(MARKER);
        if !force && std::fs::read_to_string(&marker).is_ok_and(|m| m == wanted) {
            if let Some(args) = forge_args(dir, v) {
                return Ok(args);
            }
        }
        let _ = std::fs::remove_file(&marker);
        let installer = forge::fetch_installer(self, kind, game, v).await?;
        let installer = std::path::absolute(&installer).map_err(|e| LoaderError::io(&installer, e))?;
        let mut cmd = tokio::process::Command::new(java);
        cmd.arg("-jar").arg(&installer).arg("--installServer").current_dir(dir).stdin(std::process::Stdio::null()).kill_on_drop(true);
        #[cfg(windows)]
        cmd.creation_flags(0x0800_0000);
        let out = tokio::time::timeout(Duration::from_secs(15 * 60), cmd.output())
            .await
            .map_err(|_| LoaderError::Invalid(format!("the {} server installer took too long", kind.name())))?
            .map_err(|e| LoaderError::io(java, e))?;
        let args = forge_args(dir, v);
        match args {
            Some(args) if out.status.success() => {
                write_atomic(&marker, wanted.as_bytes())?;
                Ok(args)
            }
            _ => {
                let all = [out.stdout, out.stderr].concat();
                let all = String::from_utf8_lossy(&all);
                let lines: Vec<&str> = all.lines().filter(|l| !l.trim().is_empty()).collect();
                let tail = lines[lines.len().saturating_sub(6)..].join("\n");
                Err(LoaderError::Invalid(format!("the {} server installer failed:\n{tail}", kind.name())))
            }
        }
    }
}

fn text(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// How an installed Forge or NeoForge server starts: since 1.17 with an
/// argument file inside `libraries/`, before that with a jar next to it.
fn forge_args(dir: &Path, version: &str) -> Option<Vec<String>> {
    let name = if cfg!(windows) { "win_args.txt" } else { "unix_args.txt" };
    for group in ["net/neoforged/neoforge", "net/neoforged/forge", "net/minecraftforge/forge"] {
        for e in std::fs::read_dir(dir.join("libraries").join(group)).into_iter().flatten().flatten() {
            let v = e.file_name().to_string_lossy().into_owned();
            if (v == version || v.ends_with(&format!("-{version}"))) && e.path().join(name).is_file() {
                return Some(vec![format!("@libraries/{group}/{v}/{name}"), "nogui".into()]);
            }
        }
    }
    let jar = std::fs::read_dir(dir).ok()?.flatten().filter_map(|e| e.file_name().into_string().ok()).find(|n| {
        n.ends_with(".jar") && !n.contains("installer") && (n.starts_with("forge-") || n.starts_with("minecraftforge-")) && n.contains(version)
    })?;
    Some(vec!["-jar".into(), jar, "nogui".into()])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_how_forge_servers_start() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(forge_args(d.path(), "14.23.5.2860"), None);
        std::fs::write(d.path().join("forge-1.12.2-14.23.5.2860-installer.jar"), "").unwrap();
        std::fs::write(d.path().join("forge-1.12.2-14.23.5.2860.jar"), "").unwrap();
        assert_eq!(forge_args(d.path(), "14.23.5.2860").unwrap(), ["-jar", "forge-1.12.2-14.23.5.2860.jar", "nogui"]);
        let file = if cfg!(windows) { "win_args.txt" } else { "unix_args.txt" };
        let lib = d.path().join("libraries/net/neoforged/neoforge/21.1.268");
        std::fs::create_dir_all(&lib).unwrap();
        std::fs::write(lib.join(file), "").unwrap();
        assert_eq!(forge_args(d.path(), "21.1.268").unwrap()[0], format!("@libraries/net/neoforged/neoforge/21.1.268/{file}"));
        assert_eq!(forge_args(d.path(), "21.1.1"), None, "another build's files don't count");
    }
}
