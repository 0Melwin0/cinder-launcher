//! A dedicated server's folder: `server.properties`, player lists, the EULA
//! file, what the console says, and what to copy from an instance.

pub mod console;
pub mod geyser;
pub mod icon;
pub mod players;
mod properties;

pub use properties::Properties;

use std::path::{Path, PathBuf};

#[derive(Debug, thiserror::Error)]
pub enum ServerError {
    #[error("{}: {source}", path.display())]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("{0}")]
    Invalid(String),
}

impl ServerError {
    fn io(path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        Self::Io { path: path.into(), source }
    }
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), ServerError> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    std::fs::write(&tmp, bytes).map_err(|e| ServerError::io(&tmp, e))?;
    std::fs::rename(&tmp, path).map_err(|e| ServerError::io(path, e))
}

/// Whether whoever runs the server has accepted Minecraft's EULA.
pub fn eula_accepted(dir: &Path) -> bool {
    std::fs::read_to_string(dir.join("eula.txt"))
        .is_ok_and(|t| t.lines().any(|l| l.split_once('=').is_some_and(|(k, v)| k.trim() == "eula" && v.trim().eq_ignore_ascii_case("true"))))
}

/// Record that the user accepted it. Only call this for an explicit yes.
pub fn accept_eula(dir: &Path) -> Result<(), ServerError> {
    write_atomic(&dir.join("eula.txt"), b"#Accepted in Cinder Launcher. https://aka.ms/MinecraftEULA\neula=true\n")
}

/// Game folders that hold settings mods need on both sides.
const SHARED: [&str; 8] = ["config", "defaultconfigs", "kubejs", "scripts", "global_packs", "openloader", "patchouli_books", "datapacks"];

/// Copy mod settings from an instance's game folder to a server's.
pub fn copy_configs(from: &Path, to: &Path) -> Result<(), ServerError> {
    for name in SHARED {
        if from.join(name).is_dir() {
            copy_dir(&from.join(name), &to.join(name))?;
        }
    }
    Ok(())
}

/// Copy a singleplayer world to be the server's. `to` must not exist yet.
pub fn copy_world(from: &Path, to: &Path) -> Result<(), ServerError> {
    if !from.join("level.dat").is_file() {
        return Err(ServerError::Invalid(format!("{} isn't a Minecraft world.", from.display())));
    }
    if to.exists() {
        return Err(ServerError::Invalid(format!("{} already exists.", to.display())));
    }
    copy_dir(from, to)
}

fn copy_dir(from: &Path, to: &Path) -> Result<(), ServerError> {
    std::fs::create_dir_all(to).map_err(|e| ServerError::io(to, e))?;
    for e in std::fs::read_dir(from).map_err(|e| ServerError::io(from, e))? {
        let e = e.map_err(|e| ServerError::io(from, e))?;
        let (src, dst) = (e.path(), to.join(e.file_name()));
        let kind = e.file_type().map_err(|e| ServerError::io(&src, e))?;
        if kind.is_dir() {
            copy_dir(&src, &dst)?;
        } else if kind.is_file() && e.file_name() != "session.lock" {
            std::fs::copy(&src, &dst).map_err(|e| ServerError::io(&src, e))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eula() {
        let d = tempfile::tempdir().unwrap();
        assert!(!eula_accepted(d.path()));
        std::fs::write(d.path().join("eula.txt"), "#By changing the setting below to TRUE\neula=false\n").unwrap();
        assert!(!eula_accepted(d.path()));
        accept_eula(d.path()).unwrap();
        assert!(eula_accepted(d.path()));
    }

    #[test]
    fn copies_world_and_configs() {
        let d = tempfile::tempdir().unwrap();
        let (inst, srv) = (d.path().join("i"), d.path().join("s"));
        for f in ["saves/My World/level.dat", "saves/My World/session.lock", "saves/My World/region/r.0.0.mca", "config/a/b.toml", "screenshots/x.png", "options.txt"] {
            std::fs::create_dir_all(inst.join(f).parent().unwrap()).unwrap();
            std::fs::write(inst.join(f), f).unwrap();
        }
        copy_configs(&inst, &srv).unwrap();
        copy_world(&inst.join("saves/My World"), &srv.join("world")).unwrap();
        assert!(srv.join("config/a/b.toml").is_file() && srv.join("world/region/r.0.0.mca").is_file());
        assert!(!srv.join("world/session.lock").exists() && !srv.join("screenshots").exists() && !srv.join("options.txt").exists());
        assert!(copy_world(&inst.join("saves/My World"), &srv.join("world")).is_err(), "never over an existing world");
        assert!(copy_world(&inst.join("config"), &srv.join("w2")).is_err());
    }
}
