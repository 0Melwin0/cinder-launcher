//! Forge-style installer processors: small Java programs, listed in the
//! installer's `install_profile.json`, that turn the vanilla jar into the
//! patched one. Arguments use two kinds of references:
//!
//! - `[group:artifact:version[:classifier][@ext]]`: a file under `libraries/`;
//! - `{KEY}`: a value from the profile's `data` map or a built-in
//!   (`SIDE`, `MINECRAFT_JAR`, `MINECRAFT_VERSION`, `ROOT`, `INSTALLER`, `LIBRARY_DIR`).
//!
//! A processor whose declared outputs already exist with the expected SHA-1
//! is skipped, so re-running an install is cheap.

use crate::LoaderError;
use launcher_download::{hash_file, ExpectedHash};
use launcher_mc::maven::MavenCoord;
use launcher_mc::Layout;
use serde::Deserialize;
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Deserialize)]
pub struct Processor {
    pub jar: String,
    #[serde(default)]
    pub classpath: Vec<String>,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub outputs: HashMap<String, String>,
    #[serde(default)]
    pub sides: Option<Vec<String>>,
}

impl Processor {
    pub fn runs_on_client(&self) -> bool {
        self.sides.as_ref().is_none_or(|s| s.iter().any(|s| s == "client"))
    }

    /// A short name for messages: the task name if it has one, else the jar.
    pub fn label(&self) -> String {
        match self.args.iter().position(|a| a == "--task") {
            Some(i) if i + 1 < self.args.len() => self.args[i + 1].clone(),
            _ => self.jar.clone(),
        }
    }
}

pub struct Context<'a> {
    pub layout: &'a Layout,
    pub java: &'a Path,
    /// Fully resolved values (built-ins plus the profile's client `data`).
    pub data: HashMap<String, String>,
}

pub fn library_path(layout: &Layout, coord: &str) -> Result<PathBuf, LoaderError> {
    let c = MavenCoord::parse(coord).ok_or_else(|| LoaderError::Invalid(format!("bad library reference [{coord}]")))?;
    Ok(layout.library(&c.path()))
}

/// Resolve one `data` value from the profile: `[coord]` is a library path,
/// `'text'` a literal, `/path` a file inside the installer (already
/// extracted to `extracted`), anything else is used as is.
pub fn resolve_data_value(layout: &Layout, raw: &str, extracted: &Path) -> Result<String, LoaderError> {
    if let Some(coord) = raw.strip_prefix('[').and_then(|r| r.strip_suffix(']')) {
        return Ok(library_path(layout, coord)?.to_string_lossy().into_owned());
    }
    if let Some(lit) = raw.strip_prefix('\'').and_then(|r| r.strip_suffix('\'')) {
        return Ok(lit.to_string());
    }
    if let Some(rel) = raw.strip_prefix('/') {
        return Ok(safe_join(extracted, rel).to_string_lossy().into_owned());
    }
    Ok(raw.to_string())
}

/// Substitute an argument: `[coord]` as a whole, or `{KEY}` anywhere in it.
pub fn substitute(ctx: &Context, arg: &str) -> Result<String, LoaderError> {
    if let Some(coord) = arg.strip_prefix('[').and_then(|r| r.strip_suffix(']')) {
        return Ok(library_path(ctx.layout, coord)?.to_string_lossy().into_owned());
    }
    let mut out = String::with_capacity(arg.len());
    let mut rest = arg;
    while let Some(start) = rest.find('{') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let end = after
            .find('}')
            .ok_or_else(|| LoaderError::Invalid(format!("unterminated {{ in installer argument {arg:?}")))?;
        let key = &after[..end];
        let value = ctx
            .data
            .get(key)
            .ok_or_else(|| LoaderError::Invalid(format!("installer argument uses unknown value {{{key}}}")))?;
        out.push_str(value);
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

/// Run every client-side processor in order.
pub async fn run_all(ctx: &Context<'_>, processors: &[Processor]) -> Result<(), LoaderError> {
    for p in processors.iter().filter(|p| p.runs_on_client()) {
        run_one(ctx, p).await?;
    }
    Ok(())
}

async fn outputs_valid(outputs: &[(PathBuf, String)]) -> bool {
    for (path, sha1) in outputs {
        match hash_file(path, &ExpectedHash::sha1(sha1.clone())).await {
            Ok(actual) if actual.eq_ignore_ascii_case(sha1) => {}
            _ => return false,
        }
    }
    true
}

async fn run_one(ctx: &Context<'_>, p: &Processor) -> Result<(), LoaderError> {
    let step = p.label();
    let outputs = p
        .outputs
        .iter()
        .map(|(k, v)| {
            let path = PathBuf::from(substitute(ctx, k)?);
            let sha = substitute(ctx, v)?.trim_matches('\'').to_ascii_lowercase();
            Ok((path, sha))
        })
        .collect::<Result<Vec<_>, LoaderError>>()?;
    if !outputs.is_empty() && outputs_valid(&outputs).await {
        tracing::debug!(%step, "processor outputs already valid, skipping");
        return Ok(());
    }

    let jar = library_path(ctx.layout, &p.jar)?;
    let mut classpath = vec![jar.clone()];
    for c in &p.classpath {
        classpath.push(library_path(ctx.layout, c)?);
    }
    if let Some(missing) = classpath.iter().find(|p| !p.is_file()) {
        return Err(LoaderError::Invalid(format!("installer step {step} needs {}, which is missing", missing.display())));
    }
    let main_class = {
        let jar = jar.clone();
        tokio::task::spawn_blocking(move || main_class(&jar))
            .await
            .map_err(|e| LoaderError::Invalid(e.to_string()))??
    };
    let args = p.args.iter().map(|a| substitute(ctx, a)).collect::<Result<Vec<_>, _>>()?;
    let sep = if cfg!(windows) { ";" } else { ":" };
    let cp = classpath.iter().map(|p| p.to_string_lossy()).collect::<Vec<_>>().join(sep);

    tracing::info!(%step, "running installer step");
    let started = std::time::Instant::now();
    let mut cmd = tokio::process::Command::new(ctx.java);
    cmd.arg("-cp").arg(cp).arg(&main_class).args(&args).current_dir(ctx.layout.root());
    cmd.stdin(std::process::Stdio::null());
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    let out = cmd.output().await.map_err(|e| LoaderError::io(ctx.java, e))?;
    if !out.status.success() {
        let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
        text.push_str(&String::from_utf8_lossy(&out.stderr));
        // The end of the output is where the reason is.
        let tail: Vec<&str> = text.lines().rev().take(25).collect();
        let output = tail.into_iter().rev().collect::<Vec<_>>().join("\n");
        return Err(LoaderError::Processor { step, code: out.status.code(), output });
    }
    tracing::info!(%step, ms = started.elapsed().as_millis() as u64, "installer step done");

    for (path, sha1) in &outputs {
        let actual = hash_file(path, &ExpectedHash::sha1(sha1.clone()))
            .await
            .map_err(|e| LoaderError::io(path, e))?;
        if !actual.eq_ignore_ascii_case(sha1) {
            return Err(LoaderError::ProcessorOutput { step, path: path.clone(), expected: sha1.clone(), actual });
        }
    }
    Ok(())
}

/// `Main-Class` from a jar's manifest.
pub fn main_class(jar: &Path) -> Result<String, LoaderError> {
    let zerr = |reason: String| LoaderError::Zip { path: jar.to_path_buf(), reason };
    let file = std::fs::File::open(jar).map_err(|e| LoaderError::io(jar, e))?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| zerr(e.to_string()))?;
    let mut manifest = String::new();
    zip.by_name("META-INF/MANIFEST.MF")
        .map_err(|e| zerr(e.to_string()))?
        .read_to_string(&mut manifest)
        .map_err(|e| zerr(e.to_string()))?;
    // Manifest lines wrap at 72 bytes; continuation lines start with a space.
    let unfolded = manifest.replace("\r\n", "\n").replace("\n ", "");
    unfolded
        .lines()
        .find_map(|l| l.strip_prefix("Main-Class:"))
        .map(|s| s.trim().to_string())
        .ok_or_else(|| zerr("manifest has no Main-Class".into()))
}

/// Join a `/`-separated archive path under `base`, dropping anything that
/// could escape it.
pub fn safe_join(base: &Path, rel: &str) -> PathBuf {
    let mut p = base.to_path_buf();
    for part in rel.split(['/', '\\']) {
        if part.is_empty() || part == "." || part == ".." || part.contains(':') {
            continue;
        }
        p.push(part);
    }
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn substitutes_references() {
        let layout = Layout::new("/data");
        let ctx = Context {
            layout: &layout,
            java: Path::new("java"),
            data: HashMap::from([("ROOT".to_string(), "/data".to_string()), ("SIDE".to_string(), "client".to_string())]),
        };
        assert_eq!(substitute(&ctx, "{ROOT}/libraries/").unwrap(), "/data/libraries/");
        assert_eq!(substitute(&ctx, "--side={SIDE}").unwrap(), "--side=client");
        let lib = substitute(&ctx, "[net.neoforged:minecraft-client-patched:1.0]").unwrap();
        assert!(lib.replace('\\', "/").ends_with("libraries/net/neoforged/minecraft-client-patched/1.0/minecraft-client-patched-1.0.jar"));
        assert!(substitute(&ctx, "{NOPE}").is_err());
        assert_eq!(substitute(&ctx, "plain").unwrap(), "plain");
    }

    #[test]
    fn data_values() {
        let layout = Layout::new("/data");
        let ex = Path::new("/tmp/x");
        assert_eq!(resolve_data_value(&layout, "'26.4.1-1'", ex).unwrap(), "26.4.1-1");
        assert_eq!(PathBuf::from(resolve_data_value(&layout, "/data/client.lzma", ex).unwrap()), Path::new("/tmp/x/data/client.lzma"));
        assert_eq!(PathBuf::from(resolve_data_value(&layout, "/../../etc/x", ex).unwrap()), Path::new("/tmp/x/etc/x"));
    }

    #[test]
    fn client_side_filter() {
        let p: Processor = serde_json::from_str(r#"{"jar":"a:b:1","sides":["server"],"args":["--task","EXTRACT_FILES"]}"#).unwrap();
        assert!(!p.runs_on_client());
        assert_eq!(p.label(), "EXTRACT_FILES");
        let p: Processor = serde_json::from_str(r#"{"jar":"a:b:1"}"#).unwrap();
        assert!(p.runs_on_client());
    }
}
