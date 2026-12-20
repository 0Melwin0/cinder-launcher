//! Run a Java executable to learn its version and architecture.

use crate::JavaError;
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JavaInstall {
    pub path: PathBuf,
    /// Full `java.version`, e.g. `21.0.5` or `1.8.0_402`.
    pub version: String,
    pub major: u32,
    /// `os.arch`, e.g. `amd64`, `aarch64`, `x86`.
    pub arch: String,
    pub vendor: String,
}

impl JavaInstall {
    pub fn is_64bit(&self) -> bool {
        matches!(self.arch.as_str(), "amd64" | "x86_64" | "aarch64" | "arm64" | "ppc64le" | "riscv64")
    }
}

/// `1.8.0_402` -> 8, `21.0.5` -> 21, `17-ea` -> 17.
pub fn parse_major(version: &str) -> Option<u32> {
    let mut parts = version.split(['.', '_', '-', '+']);
    let first = parts.next()?;
    let n = if first == "1" { parts.next()? } else { first };
    n.parse().ok()
}

/// Parse the output of `java -XshowSettings:properties -version`.
pub fn parse_properties(path: &Path, output: &str) -> Option<JavaInstall> {
    let mut version = None;
    let mut arch = None;
    let mut vendor = String::new();
    for line in output.lines() {
        let Some((k, v)) = line.trim().split_once(" = ") else { continue };
        match k {
            "java.version" => version = Some(v.trim().to_string()),
            "os.arch" => arch = Some(v.trim().to_string()),
            "java.vendor" => vendor = v.trim().to_string(),
            _ => {}
        }
    }
    let version = version?;
    Some(JavaInstall {
        path: path.to_path_buf(),
        major: parse_major(&version)?,
        version,
        arch: arch?,
        vendor,
    })
}

pub async fn probe(path: &Path) -> Result<JavaInstall, JavaError> {
    let mut cmd = tokio::process::Command::new(path);
    cmd.args(["-XshowSettings:properties", "-version"])
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    let out = tokio::time::timeout(Duration::from_secs(15), cmd.output())
        .await
        .map_err(|_| JavaError::Probe { path: path.into(), reason: "timed out".into() })?
        .map_err(|e| JavaError::Probe { path: path.into(), reason: e.to_string() })?;
    // Properties go to stderr; some builds print to stdout.
    let text = format!(
        "{}\n{}",
        String::from_utf8_lossy(&out.stderr),
        String::from_utf8_lossy(&out.stdout)
    );
    parse_properties(path, &text).ok_or_else(|| JavaError::Probe {
        path: path.into(),
        reason: "could not read java.version / os.arch from output".into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn majors() {
        assert_eq!(parse_major("1.8.0_402"), Some(8));
        assert_eq!(parse_major("21.0.5"), Some(21));
        assert_eq!(parse_major("17-ea"), Some(17));
        assert_eq!(parse_major("25"), Some(25));
        assert_eq!(parse_major("x"), None);
    }

    #[test]
    fn parses_output() {
        let out = "Property settings:\n    java.vendor = Eclipse Adoptium\n    java.version = 21.0.5\n    os.arch = amd64\n\nopenjdk version \"21.0.5\"";
        let j = parse_properties(Path::new("java"), out).unwrap();
        assert_eq!(j.major, 21);
        assert_eq!(j.arch, "amd64");
        assert_eq!(j.vendor, "Eclipse Adoptium");
        assert!(j.is_64bit());
    }
}
