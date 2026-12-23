//! Java versions the user installs by hand: Eclipse Temurin builds from
//! Adoptium, checked against their published SHA-256.

use crate::discover::{find_java, JAVA_EXE};
use crate::probe::{probe, JavaInstall};
use crate::runtime::safe_join;
use crate::JavaError;
use launcher_download::{Engine, Job, Progress};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub const ADOPTIUM_API: &str = "https://api.adoptium.net/v3";

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct JavaRelease {
    pub major: u32,
    /// Long-term support.
    pub lts: bool,
}

#[derive(Deserialize)]
struct Available {
    available_releases: Vec<u32>,
    available_lts_releases: Vec<u32>,
}

#[derive(Deserialize)]
struct Asset {
    binary: Binary,
}

#[derive(Deserialize)]
struct Binary {
    package: Package,
}

#[derive(Clone, Deserialize)]
struct Package {
    name: String,
    link: String,
    size: u64,
    checksum: String,
}

/// Adoptium's (os, architecture) for this machine.
fn platform() -> Option<(&'static str, &'static str)> {
    use std::env::consts::{ARCH, OS};
    let os = match OS {
        "windows" => "windows",
        "macos" => "mac",
        "linux" => "linux",
        _ => return None,
    };
    let arch = match ARCH {
        "x86_64" => "x64",
        "x86" => "x86-32",
        "aarch64" => "aarch64",
        _ => return None,
    };
    Some((os, arch))
}

pub struct Temurin {
    engine: Engine,
    api: String,
    /// `<data>/runtimes`
    root: PathBuf,
}

impl Temurin {
    pub fn new(engine: Engine, root: impl Into<PathBuf>) -> Self {
        Self::with_api(engine, ADOPTIUM_API, root)
    }

    pub fn with_api(engine: Engine, api: &str, root: impl Into<PathBuf>) -> Self {
        Self { engine, api: api.trim_end_matches('/').into(), root: root.into() }
    }

    async fn json<T: serde::de::DeserializeOwned>(&self, path: &str) -> Result<T, JavaError> {
        let fail = |e: reqwest::Error| JavaError::Adoptium(e.without_url().to_string());
        let r = self.engine.client().get(format!("{}{path}", self.api)).send().await.map_err(fail)?;
        r.error_for_status().map_err(fail)?.json().await.map_err(fail)
    }

    /// Every Java version that can be installed, newest first.
    pub async fn releases(&self) -> Result<Vec<JavaRelease>, JavaError> {
        let a: Available = self.json("/info/available_releases").await?;
        let mut v: Vec<_> = a
            .available_releases
            .into_iter()
            .map(|major| JavaRelease { major, lts: a.available_lts_releases.contains(&major) })
            .collect();
        v.sort_by_key(|r| std::cmp::Reverse(r.major));
        Ok(v)
    }

    /// The smaller runtime (JRE), or the full kit (JDK) where there is none.
    async fn package(&self, major: u32) -> Result<Package, JavaError> {
        let (os, arch) = platform().ok_or(JavaError::UnsupportedPlatform)?;
        for image in ["jre", "jdk"] {
            let assets: Vec<Asset> = self
                .json(&format!("/assets/latest/{major}/hotspot?os={os}&architecture={arch}&image_type={image}&vendor=eclipse"))
                .await?;
            if let Some(a) = assets.into_iter().next() {
                return Ok(a.binary.package);
            }
        }
        Err(JavaError::NoBuild { major })
    }

    /// Install Java `major`, or replace it with the newest build. The version
    /// already there keeps working until the new one is complete and has run.
    pub async fn install(&self, major: u32, progress: Arc<Progress>) -> Result<JavaInstall, JavaError> {
        let pkg = self.package(major).await?;
        let zip = pkg.name.ends_with(".zip");
        if !zip && !pkg.name.ends_with(".tar.gz") {
            return Err(JavaError::NoBuild { major });
        }
        let dir = self.root.join(format!("temurin-{major}"));
        let archive = self.root.join(format!(".temurin-{major}.archive"));
        let staged = self.root.join(format!(".temurin-{major}.new"));
        let job = Job::new(&pkg.link, &archive).sha256(&pkg.checksum).size(pkg.size);
        let report = self.engine.download_all(vec![job], progress).await;
        if let Some((_, e)) = report.failed.into_iter().next() {
            return Err(e.into());
        }

        let (a, s) = (archive.clone(), staged.clone());
        let unpacked = tokio::task::spawn_blocking(move || {
            remove(&s)?;
            if zip { unzip(&a, &s) } else { untar(&a, &s) }
        })
        .await
        .map_err(|e| JavaError::Adoptium(e.to_string()))?;
        let result = match unpacked {
            Ok(()) => self.put_in_place(&staged, &dir).await,
            Err(e) => Err(e),
        };
        let _ = std::fs::remove_file(&archive);
        let _ = remove(&staged);
        result
    }

    async fn put_in_place(&self, staged: &Path, dir: &Path) -> Result<JavaInstall, JavaError> {
        let missing = || JavaError::Archive(format!("it has no {JAVA_EXE}"));
        probe(&find_java(staged).ok_or_else(missing)?).await?;
        let old = dir.with_extension("old");
        remove(&old)?;
        if dir.exists() {
            std::fs::rename(dir, &old).map_err(|e| JavaError::InUse { path: dir.into(), source: e })?;
        }
        if let Err(source) = std::fs::rename(staged, dir) {
            let _ = std::fs::rename(&old, dir);
            return Err(JavaError::Io { path: dir.into(), source });
        }
        let _ = remove(&old);
        probe(&find_java(dir).ok_or_else(missing)?).await
    }
}

/// Delete the Java that `java` belongs to. Only Java kept in `root` (our
/// runtimes folder) can be removed.
pub fn uninstall(root: &Path, java: &Path) -> Result<(), JavaError> {
    let first = java.strip_prefix(root).ok().and_then(|r| r.components().next());
    let Some(std::path::Component::Normal(name)) = first else {
        return Err(JavaError::NotManaged(java.into()));
    };
    let dir = root.join(name);
    if !dir.is_dir() || java.components().any(|c| c == std::path::Component::ParentDir) {
        return Err(JavaError::NotManaged(java.into()));
    }
    // Renaming fails as a whole while that Java is running, so it's never
    // left half deleted.
    let gone = root.join(format!(".removing-{}", name.to_string_lossy()));
    remove(&gone)?;
    std::fs::rename(&dir, &gone).map_err(|e| JavaError::InUse { path: dir, source: e })?;
    remove(&gone)
}

fn remove(dir: &Path) -> Result<(), JavaError> {
    match std::fs::remove_dir_all(dir) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(JavaError::Io { path: dir.into(), source: e }),
        _ => Ok(()),
    }
}

/// Where an archive entry goes: its top folder ("jdk-21.0.13+1-jre") is dropped.
fn entry_dest(to: &Path, name: &str) -> Result<Option<PathBuf>, JavaError> {
    let name = name.trim_start_matches("./");
    let Some((_, rel)) = name.split_once('/') else { return Ok(None) };
    if rel.is_empty() {
        return Ok(None);
    }
    safe_join(to, rel).map(Some).ok_or_else(|| JavaError::Archive(format!("unsafe path {name}")))
}

fn unzip(archive: &Path, to: &Path) -> Result<(), JavaError> {
    let io = |p: &Path| { let path = p.to_path_buf(); move |source| JavaError::Io { path, source } };
    let bad = |e: zip::result::ZipError| JavaError::Archive(e.to_string());
    let file = std::fs::File::open(archive).map_err(io(archive))?;
    let mut z = zip::ZipArchive::new(std::io::BufReader::new(file)).map_err(bad)?;
    for i in 0..z.len() {
        let mut e = z.by_index(i).map_err(bad)?;
        let Some(dest) = entry_dest(to, e.name())? else { continue };
        if e.is_dir() {
            std::fs::create_dir_all(&dest).map_err(io(&dest))?;
            continue;
        }
        if let Some(p) = dest.parent() {
            std::fs::create_dir_all(p).map_err(io(p))?;
        }
        let mut out = std::fs::File::create(&dest).map_err(io(&dest))?;
        std::io::copy(&mut e, &mut out).map_err(io(&dest))?;
    }
    Ok(())
}

fn untar(archive: &Path, to: &Path) -> Result<(), JavaError> {
    let io = |p: &Path| { let path = p.to_path_buf(); move |source| JavaError::Io { path, source } };
    let file = std::fs::File::open(archive).map_err(io(archive))?;
    let mut t = tar::Archive::new(flate2::read::GzDecoder::new(std::io::BufReader::new(file)));
    std::fs::create_dir_all(to).map_err(io(to))?;
    for e in t.entries().map_err(io(archive))? {
        let mut e = e.map_err(io(archive))?;
        let name = e.path().map_err(io(archive))?.to_string_lossy().into_owned();
        let Some(dest) = entry_dest(to, &name)? else { continue };
        if e.header().entry_type().is_hard_link() {
            return Err(JavaError::Archive("it contains a hard link".into()));
        }
        // Links may only point inside the runtime.
        if let Some(target) = e.link_name().map_err(io(archive))? {
            let depth = dest.strip_prefix(to).map_or(0, |r| r.components().count() - 1);
            let ups = target.components().filter(|c| *c == std::path::Component::ParentDir).count();
            if target.is_absolute() || ups > depth {
                return Err(JavaError::Archive(format!("unsafe link {name}")));
            }
        }
        if let Some(p) = dest.parent() {
            std::fs::create_dir_all(p).map_err(io(p))?;
        }
        e.unpack(&dest).map_err(io(&dest))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn unzip_drops_the_top_folder_and_refuses_escapes() {
        let t = tempfile::tempdir().unwrap();
        let make = |name: &str, entry: &str| {
            let p = t.path().join(name);
            let mut z = zip::ZipWriter::new(std::fs::File::create(&p).unwrap());
            z.start_file(entry, zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(b"x").unwrap();
            z.finish().unwrap();
            p
        };
        let to = t.path().join("out");
        unzip(&make("a.zip", "jdk-21+1-jre/bin/java.exe"), &to).unwrap();
        assert!(to.join("bin/java.exe").is_file());
        assert!(matches!(unzip(&make("b.zip", "jdk/../../evil"), &to), Err(JavaError::Archive(_))));
    }

    #[test]
    fn untar_drops_the_top_folder_and_refuses_bad_links() {
        let t = tempfile::tempdir().unwrap();
        let p = t.path().join("a.tar.gz");
        let mut b = tar::Builder::new(flate2::write::GzEncoder::new(std::fs::File::create(&p).unwrap(), Default::default()));
        let mut h = tar::Header::new_gnu();
        h.set_size(1);
        h.set_mode(0o755);
        b.append_data(&mut h.clone(), "jdk-21/bin/java", &b"x"[..]).unwrap();
        b.into_inner().unwrap().finish().unwrap();
        let to = t.path().join("out");
        untar(&p, &to).unwrap();
        assert!(to.join("bin/java").is_file());

        let mut b = tar::Builder::new(flate2::write::GzEncoder::new(std::fs::File::create(&p).unwrap(), Default::default()));
        let mut h = tar::Header::new_gnu();
        h.set_entry_type(tar::EntryType::Symlink);
        h.set_size(0);
        b.append_link(&mut h, "jdk-21/lib/x", "../../../etc").unwrap();
        b.into_inner().unwrap().finish().unwrap();
        assert!(matches!(untar(&p, &to), Err(JavaError::Archive(_))));
    }

    #[test]
    fn uninstall_only_touches_our_runtimes() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("runtimes");
        let java = root.join("temurin-21/bin").join(JAVA_EXE);
        std::fs::create_dir_all(java.parent().unwrap()).unwrap();
        std::fs::write(&java, b"").unwrap();
        let other = t.path().join("Java/bin").join(JAVA_EXE);
        std::fs::create_dir_all(other.parent().unwrap()).unwrap();
        std::fs::write(&other, b"").unwrap();
        for bad in [other.clone(), root.clone(), root.join("temurin-21/../../Java/bin/java"), root.join("..").join("Java")] {
            assert!(matches!(uninstall(&root, &bad), Err(JavaError::NotManaged(_))), "{}", bad.display());
        }
        assert!(other.exists() && java.exists());
        uninstall(&root, &java).unwrap();
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 0);
    }

    /// Real download; run with `--ignored`.
    #[tokio::test]
    #[ignore = "downloads about 40 MB from Adoptium"]
    async fn installs_a_real_java() {
        let t = tempfile::tempdir().unwrap();
        let tem = Temurin::new(Engine::new(Default::default()).unwrap(), t.path());
        assert!(tem.releases().await.unwrap().contains(&JavaRelease { major: 21, lts: true }));
        for _ in 0..2 {
            // The second round replaces the first.
            let j = tem.install(8, Arc::default()).await.unwrap();
            assert_eq!(j.major, 8);
        }
        let left: Vec<_> = std::fs::read_dir(t.path()).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(left, ["temurin-8"]);
        assert!(matches!(tem.install(5, Arc::default()).await, Err(JavaError::NoBuild { .. } | JavaError::Adoptium(_))));
    }
}
