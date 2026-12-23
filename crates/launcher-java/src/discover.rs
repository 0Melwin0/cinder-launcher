//! Find Java installations on this machine.

use crate::probe::{probe, JavaInstall};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

pub const JAVA_EXE: &str = if cfg!(windows) { "java.exe" } else { "java" };

/// Candidate executables: JAVA_HOME, PATH, vendor install folders, the official
/// launcher's runtimes and `extra_roots` (e.g. our managed runtimes dir).
pub fn candidates(extra_roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(home) = std::env::var_os("JAVA_HOME") {
        out.push(PathBuf::from(home).join("bin").join(JAVA_EXE));
    }
    if let Some(path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path) {
            out.push(dir.join(JAVA_EXE));
        }
    }

    let mut roots: Vec<PathBuf> = extra_roots.to_vec();
    if cfg!(windows) {
        for var in ["ProgramFiles", "ProgramFiles(x86)", "ProgramW6432"] {
            if let Some(pf) = std::env::var_os(var) {
                let pf = PathBuf::from(pf);
                for vendor in [
                    "Java", "Eclipse Adoptium", "Eclipse Foundation", "AdoptOpenJDK", "Microsoft",
                    "Zulu", "BellSoft", "Amazon Corretto", "Semeru", "OpenJDK", "GraalVM",
                ] {
                    roots.push(pf.join(vendor));
                }
            }
        }
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            roots.push(
                PathBuf::from(local)
                    .join("Packages/Microsoft.4297127D64EC6_8wekyb3d8bbwe/LocalCache/Local/runtime"),
            );
        }
        if let Some(appdata) = std::env::var_os("APPDATA") {
            roots.push(PathBuf::from(appdata).join(".minecraft/runtime"));
        }
    } else if cfg!(target_os = "macos") {
        roots.push("/Library/Java/JavaVirtualMachines".into());
        if let Some(home) = std::env::var_os("HOME") {
            roots.push(PathBuf::from(home).join("Library/Java/JavaVirtualMachines"));
        }
    } else {
        for r in ["/usr/lib/jvm", "/usr/lib64/jvm", "/usr/java", "/opt/java", "/opt/jdk"] {
            roots.push(r.into());
        }
        if let Some(home) = std::env::var_os("HOME") {
            let home = PathBuf::from(home);
            roots.push(home.join(".sdkman/candidates/java"));
            roots.push(home.join(".jdks"));
        }
    }
    for root in roots {
        scan(&root, 4, &mut out);
    }
    out
}

/// The Java executable of one unpacked runtime (macOS nests it deeper).
pub(crate) fn find_java(dir: &Path) -> Option<PathBuf> {
    let mut out = Vec::new();
    scan(dir, 3, &mut out);
    out.into_iter().next()
}

/// Look for `bin/java` up to `depth` directory levels below `dir`.
fn scan(dir: &Path, depth: u32, out: &mut Vec<PathBuf>) {
    let exe = dir.join("bin").join(JAVA_EXE);
    if exe.is_file() {
        out.push(exe);
        return;
    }
    if depth == 0 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        // Dot folders are installs or removals in progress.
        let hidden = e.file_name().to_string_lossy().starts_with('.');
        if !hidden && e.file_type().is_ok_and(|t| t.is_dir()) {
            scan(&e.path(), depth - 1, out);
        }
    }
}

/// Probe every candidate in parallel; returns working installs, newest first.
pub async fn discover(extra_roots: &[PathBuf]) -> Vec<JavaInstall> {
    let roots = extra_roots.to_vec();
    let candidates = tokio::task::spawn_blocking(move || {
        let mut seen = HashSet::new();
        candidates(&roots)
            .into_iter()
            .filter(|p| p.is_file())
            .filter_map(|p| std::fs::canonicalize(&p).ok().map(|c| (p, c)))
            .filter(|(_, c)| seen.insert(c.clone()))
            .map(|(p, _)| p)
            .collect::<Vec<_>>()
    })
    .await
    .unwrap_or_default();

    let probes = candidates.iter().map(|p| probe(p));
    let mut found: Vec<JavaInstall> = futures::future::join_all(probes)
        .await
        .into_iter()
        .filter_map(|r| r.map_err(|e| tracing::debug!(error = %e, "java probe failed")).ok())
        .collect();
    found.sort_by(|a, b| b.major.cmp(&a.major).then_with(|| a.path.cmp(&b.path)));
    found
}
