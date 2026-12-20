//! Extract native libraries (DLL/SO/DYLIB) from natives jars.

use crate::LaunchError;
use std::io::Read;
use std::path::{Path, PathBuf};

pub struct NativeJar {
    pub path: PathBuf,
    pub exclude: Vec<String>,
}

fn is_native_file(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    [".dll", ".so", ".dylib", ".jnilib"]
        .iter()
        .any(|ext| lower.ends_with(ext))
        || lower.contains(".so.")
}

/// Mojang arch name (`x86_64`, `x86`, `arm64`) to the directory names used inside
/// LWJGL natives jars.
fn arch_dir(arch: &str) -> &str {
    match arch {
        "x86_64" | "amd64" => "x64",
        "x86" => "x86",
        "arm64" | "aarch64" => "arm64",
        other => other,
    }
}

/// False if the entry lives under a directory for a different CPU architecture.
fn arch_matches(name: &str, arch: &str) -> bool {
    let mine = arch_dir(arch);
    !name
        .split('/')
        .any(|seg| matches!(seg, "x64" | "x86" | "arm64" | "arm32") && seg != mine)
}

/// Whether a natives jar classifier (e.g. `natives-windows-arm64`) targets `arch`.
pub fn classifier_matches(classifier: &str, arch: &str) -> bool {
    let mine = arch_dir(arch);
    match classifier.rsplit('-').next() {
        Some(suffix @ ("arm64" | "x86" | "x64" | "arm32")) => suffix == mine,
        _ => true,
    }
}

/// Extract native files from every jar into `dir`, flattened to file names
/// (LWJGL 3 jars keep them in `windows/x64/org/lwjgl/…`; java.library.path
/// needs them at the top). Files that already exist with the same size are
/// kept, so a running instance holding them open does not break a second launch.
/// Blocking: run on the blocking pool.
pub fn extract_natives(jars: &[NativeJar], dir: &Path, arch: &str) -> Result<usize, LaunchError> {
    std::fs::create_dir_all(dir).map_err(|e| LaunchError::io(dir, e))?;
    let mut written = 0;
    for jar in jars {
        let file = std::fs::File::open(&jar.path).map_err(|e| LaunchError::io(&jar.path, e))?;
        let mut zip = zip::ZipArchive::new(file).map_err(|e| LaunchError::Zip {
            path: jar.path.clone(),
            reason: e.to_string(),
        })?;
        for i in 0..zip.len() {
            let mut entry = zip.by_index(i).map_err(|e| LaunchError::Zip {
                path: jar.path.clone(),
                reason: e.to_string(),
            })?;
            let name = entry.name().to_string();
            if entry.is_dir()
                || name.starts_with("META-INF/")
                || jar.exclude.iter().any(|ex| name.starts_with(ex.as_str()))
                || !is_native_file(&name)
                || !arch_matches(&name, arch)
            {
                continue;
            }
            let Some(file_name) = name.rsplit('/').next().filter(|n| !n.is_empty()) else {
                continue;
            };
            let target = dir.join(file_name);
            if std::fs::metadata(&target).is_ok_and(|m| m.len() == entry.size()) {
                continue;
            }
            let mut buf = Vec::with_capacity(entry.size() as usize);
            entry.read_to_end(&mut buf).map_err(|e| LaunchError::io(&jar.path, e))?;
            std::fs::write(&target, &buf).map_err(|e| LaunchError::io(&target, e))?;
            written += 1;
        }
    }
    Ok(written)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn extracts_and_flattens() {
        let dir = tempfile::tempdir().unwrap();
        let jar = dir.path().join("n.jar");
        {
            let mut z = zip::ZipWriter::new(std::fs::File::create(&jar).unwrap());
            let opts = zip::write::SimpleFileOptions::default();
            for (name, data) in [
                ("windows/x64/org/lwjgl/lwjgl.dll", b"dll".as_slice()),
                ("META-INF/MANIFEST.MF", b"m"),
                ("org/lwjgl/Foo.class", b"c"),
                ("liblwjgl.so", b"so"),
            ] {
                z.start_file(name, opts).unwrap();
                z.write_all(data).unwrap();
            }
            z.finish().unwrap();
        }
        let out = dir.path().join("natives");
        let jars = [NativeJar { path: jar, exclude: vec![] }];
        assert_eq!(extract_natives(&jars, &out, "x86_64").unwrap(), 2);
        assert_eq!(std::fs::read(out.join("lwjgl.dll")).unwrap(), b"dll");
        assert!(out.join("liblwjgl.so").exists());
        assert!(!out.join("Foo.class").exists());
        // Second run: nothing rewritten.
        assert_eq!(extract_natives(&jars, &out, "x86_64").unwrap(), 0);
    }

    #[test]
    fn arch_filtering() {
        assert!(arch_matches("windows/x64/org/lwjgl/lwjgl.dll", "x86_64"));
        assert!(!arch_matches("windows/arm64/org/lwjgl/lwjgl.dll", "x86_64"));
        assert!(arch_matches("lwjgl64.dll", "x86_64"));
        assert!(classifier_matches("natives-windows", "x86_64"));
        assert!(!classifier_matches("natives-windows-arm64", "x86_64"));
        assert!(classifier_matches("natives-macos-arm64", "arm64"));
    }
}
