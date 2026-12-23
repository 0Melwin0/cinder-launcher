//! Where the data folder is, and moving it somewhere else.
//!
//! The default folder always stays the starting point: a small `location.json`
//! in it names the real data folder once the user has chosen another one.
//!
//! Moving copies everything, checks it, and only then switches. The old copy is
//! left alone until the user deletes it, so a move that fails or is interrupted
//! never costs any data.

use serde::{Deserialize, Serialize};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::Mutex;

const POINTER: &str = "location.json";
/// Present in a folder while data is being copied into it.
const MARKER: &str = ".cinder-moving";
/// Folder made inside a chosen folder that already holds other things.
const SUBFOLDER: &str = "Cinder Launcher";
/// The instance index: rebuilt from the instance folders, and full of absolute
/// paths, so it is never copied.
const INDEX_FILES: [&str; 6] = ["launcher.db", "launcher.db-wal", "launcher.db-shm", "servers.db", "servers.db-wal", "servers.db-shm"];
/// Everything else the launcher keeps in its data folder. Only these are moved
/// and deleted; other files someone put there are left alone. A new top-level
/// file or folder must be added here.
const OWNED: [&str; 17] = [
    "accounts.json", "assets", "backgrounds", "cache", "instances", "libraries", "meta", "natives", "runtimes", "settings.json",
    "servers", "skins", "store", "tmp", "trash", "versions", MARKER,
];

#[derive(Debug, thiserror::Error)]
pub enum LocationError {
    #[error("The data folder {} can't be found. If it's on another drive, that drive may not be connected.", .0.display())]
    Missing(PathBuf),
    #[error("{} can't be read: {why}", path.display())]
    Broken { path: PathBuf, why: String },
    #[error("{0}")]
    Refused(String),
    #[error("{}: {source}", path.display())]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
}

type Res<T> = Result<T, LocationError>;

fn io(path: &Path) -> impl FnOnce(std::io::Error) -> LocationError + '_ {
    move |source| LocationError::Io { path: path.into(), source }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Location {
    /// The data folder; `None` = the default folder itself.
    pub data_dir: Option<PathBuf>,
    /// The copy left behind by the last move.
    pub previous: Option<PathBuf>,
}

impl Location {
    pub fn read(default_root: &Path) -> Res<Self> {
        let path = default_root.join(POINTER);
        match std::fs::read(&path) {
            Ok(b) => serde_json::from_slice(&b).map_err(|e| LocationError::Broken { path, why: e.to_string() }),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(LocationError::Broken { path, why: e.to_string() }),
        }
    }

    pub fn write(&self, default_root: &Path) -> Res<()> {
        std::fs::create_dir_all(default_root).map_err(io(default_root))?;
        let path = default_root.join(POINTER);
        let tmp = default_root.join("location.json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(self).expect("serializable")).map_err(io(&tmp))?;
        std::fs::rename(&tmp, &path).map_err(io(&path))
    }

    /// Point at `data_dir` (stored as "default" when it is the default folder).
    pub fn switch(default_root: &Path, data_dir: &Path, previous: Option<PathBuf>) -> Res<()> {
        let data_dir = (!same(default_root, data_dir)).then(|| data_dir.to_path_buf());
        Self { data_dir, previous }.write(default_root)
    }
}

/// The data folder in use. A chosen folder that has disappeared is an error,
/// never a silent fresh start.
pub fn resolve(default_root: &Path) -> Res<PathBuf> {
    match Location::read(default_root)?.data_dir {
        None => Ok(default_root.to_path_buf()),
        Some(d) if d.is_dir() => Ok(d),
        Some(d) => Err(LocationError::Missing(d)),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum TargetKind {
    /// Empty (or an unfinished move): the data is moved here.
    New,
    /// Already holds launcher data: it is used as it is.
    Existing,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub path: PathBuf,
    pub kind: TargetKind,
}

/// Decide what choosing `picked` means. Never writes anything.
pub fn check_target(default_root: &Path, current: &Path, picked: &Path) -> Res<Target> {
    let refuse = |m: &str| Err(LocationError::Refused(m.into()));
    if !picked.is_absolute() {
        return refuse("Choose a full folder path.");
    }
    if same(current, picked) {
        return refuse("Cinder already uses that folder.");
    }
    let target = match look(picked)? {
        Some(kind) => Target { path: picked.into(), kind },
        // Something else lives there: keep out of its way in a subfolder.
        None => {
            let path = picked.join(SUBFOLDER);
            match look(&path)? {
                Some(kind) => Target { path, kind },
                None => return refuse("That folder and its \"Cinder Launcher\" folder already hold other files. Choose an empty folder."),
            }
        }
    };
    if same(current, &target.path) {
        return refuse("Cinder already uses that folder.");
    }
    if inside(&target.path, current) {
        return refuse("The new folder can't be inside the current data folder.");
    }
    let previous = Location::read(default_root)?.previous;
    if target.kind == TargetKind::Existing && previous.is_some_and(|p| same(&p, &target.path)) {
        return refuse("That folder holds the old copy from your last move. Delete the old copy first, then move back.");
    }
    Ok(target)
}

/// `None` = the folder holds something that isn't ours.
fn look(dir: &Path) -> Res<Option<TargetKind>> {
    let names: Vec<_> = match std::fs::read_dir(dir) {
        Ok(rd) => rd.map(|e| e.map(|e| e.file_name())).collect::<Result<_, _>>().map_err(io(dir))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => vec![],
        Err(e) => return Err(io(dir)(e)),
    };
    let has = |n: &str| names.iter().any(|x| x == n);
    if has(MARKER) || names.iter().all(|n| n == POINTER) {
        return Ok(Some(TargetKind::New));
    }
    Ok((has("instances") && (has("settings.json") || has("launcher.db"))).then_some(TargetKind::Existing))
}

/// The same place on disk, whatever the spelling.
fn same(a: &Path, b: &Path) -> bool {
    real(a) == real(b)
}

fn inside(path: &Path, dir: &Path) -> bool {
    real(path).starts_with(real(dir))
}

/// Canonical form, also for a path whose last parts don't exist yet.
fn real(p: &Path) -> PathBuf {
    if let Ok(c) = p.canonicalize() {
        return c;
    }
    match (p.parent(), p.file_name()) {
        (Some(parent), Some(name)) => real(parent).join(name),
        _ => p.to_path_buf(),
    }
}

#[derive(Debug, Default)]
pub struct MoveProgress {
    pub bytes: AtomicU64,
    pub total_bytes: AtomicU64,
    pub files: AtomicU64,
    pub total_files: AtomicU64,
}

struct Plan {
    dirs: Vec<PathBuf>,
    files: Vec<(PathBuf, u64)>,
}

/// List the launcher's files to copy, relative to `root`.
fn scan(root: &Path) -> Res<Plan> {
    let mut plan = Plan { dirs: vec![], files: vec![] };
    let mut todo = vec![PathBuf::new()];
    while let Some(rel) = todo.pop() {
        let dir = root.join(&rel);
        for e in std::fs::read_dir(&dir).map_err(io(&dir))? {
            let e = e.map_err(io(&dir))?;
            let name = e.file_name();
            let top = rel.as_os_str().is_empty();
            if top && (name == MARKER || !OWNED.iter().any(|n| name == *n)) {
                continue;
            }
            let (path, rel) = (e.path(), rel.join(&name));
            let meta = std::fs::symlink_metadata(&path).map_err(io(&path))?;
            if meta.is_dir() {
                todo.push(rel.clone());
                plan.dirs.push(rel);
            } else if meta.is_file() {
                plan.files.push((rel, meta.len()));
            } else {
                return Err(LocationError::Refused(format!(
                    "{} is a link to another place, which can't be moved. Replace it with the real folder or file first.",
                    path.display()
                )));
            }
        }
    }
    Ok(plan)
}

/// Size of what a move would copy: (files, bytes).
pub fn measure(root: &Path) -> Res<(u64, u64)> {
    let plan = scan(root)?;
    Ok((plan.files.len() as u64, plan.files.iter().map(|f| f.1).sum()))
}

/// Free space where `path` is or would be created.
pub fn free_space(path: &Path) -> Option<u64> {
    path.ancestors().find(|p| p.is_dir()).and_then(|p| fs4::available_space(p).ok())
}

/// Copy the data from `from` into `to`, then make `to` the data folder. On any
/// error nothing has switched and `from` is untouched.
pub fn move_data(default_root: &Path, from: &Path, to: &Path, progress: &MoveProgress) -> Res<()> {
    let plan = scan(from)?;
    let total: u64 = plan.files.iter().map(|f| f.1).sum();
    progress.total_bytes.store(total, Ordering::Relaxed);
    progress.total_files.store(plan.files.len() as u64, Ordering::Relaxed);
    if free_space(to).is_some_and(|free| free < total) {
        return Err(LocationError::Refused("There isn't enough free space on that drive.".into()));
    }
    let made = !to.exists();
    std::fs::create_dir_all(to).map_err(io(to))?;
    let marker = to.join(MARKER);
    std::fs::write(&marker, b"Cinder is copying its data here. Safe to delete if Cinder isn't running.\n").map_err(io(&marker))?;
    let result = copy_all(&plan, from, to, progress)
        .and_then(|()| fix_java_paths(from, to))
        .and_then(|()| std::fs::remove_file(&marker).map_err(io(&marker)))
        .and_then(|()| Location::switch(default_root, to, Some(from.to_path_buf())));
    if result.is_err() {
        // Everything in `to` came from this copy: it was empty (or a leftover
        // of an earlier attempt) when we started.
        remove_owned(to);
        if made {
            let _ = std::fs::remove_dir(to);
        }
    }
    result
}

fn copy_all(plan: &Plan, from: &Path, to: &Path, progress: &MoveProgress) -> Res<()> {
    for d in &plan.dirs {
        let d = to.join(d);
        std::fs::create_dir_all(&d).map_err(io(&d))?;
    }
    let (next, stop) = (AtomicUsize::new(0), AtomicBool::new(false));
    let failed = Mutex::new(None);
    std::thread::scope(|s| {
        for _ in 0..8 {
            s.spawn(|| {
                while !stop.load(Ordering::Relaxed) {
                    let Some((rel, len)) = plan.files.get(next.fetch_add(1, Ordering::Relaxed)) else { break };
                    if let Err(e) = copy_file(&from.join(rel), &to.join(rel), *len) {
                        stop.store(true, Ordering::Relaxed);
                        failed.lock().unwrap().get_or_insert(e);
                        break;
                    }
                    progress.bytes.fetch_add(*len, Ordering::Relaxed);
                    progress.files.fetch_add(1, Ordering::Relaxed);
                }
            });
        }
    });
    failed.into_inner().unwrap().map_or(Ok(()), Err)
}

fn copy_file(src: &Path, dst: &Path, len: u64) -> Res<()> {
    if dst.exists() {
        std::fs::remove_file(dst).map_err(io(dst))?;
    }
    std::fs::copy(src, dst).map_err(io(src))?;
    let got = std::fs::metadata(dst).map_err(io(dst))?.len();
    if got != len {
        return Err(LocationError::Refused(format!("{} changed while it was being copied. Close anything using it and try again.", src.display())));
    }
    Ok(())
}

/// Java chosen from inside the old folder must point into the new one.
fn fix_java_paths(from: &Path, to: &Path) -> Res<()> {
    fix_json(&to.join("settings.json"), "/java_path", from, to)?;
    let instances = to.join("instances");
    for e in std::fs::read_dir(&instances).into_iter().flatten().flatten() {
        fix_json(&e.path().join("instance.json"), "/java/path", from, to)?;
    }
    Ok(())
}

fn fix_json(file: &Path, pointer: &str, from: &Path, to: &Path) -> Res<()> {
    // An unreadable file is copied as it is, not a reason to fail the move.
    let Some(mut json) = std::fs::read(file).ok().and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok()) else {
        return Ok(());
    };
    let Some(v) = json.pointer_mut(pointer) else { return Ok(()) };
    let Some(moved) = v.as_str().and_then(|s| Path::new(s).strip_prefix(from).ok()).map(|rel| to.join(rel)) else { return Ok(()) };
    *v = moved.to_string_lossy().into_owned().into();
    std::fs::write(file, serde_json::to_vec_pretty(&json).expect("serializable")).map_err(io(file))
}

/// Delete the copy the last move left behind.
pub fn delete_previous(default_root: &Path, current: &Path) -> Res<()> {
    let mut loc = Location::read(default_root)?;
    let Some(old) = loc.previous.take() else { return Ok(()) };
    if same(&old, current) || inside(current, &old) {
        return Err(LocationError::Refused("That folder is in use.".into()));
    }
    let left = remove_owned(&old);
    if let Some(e) = left {
        return Err(e);
    }
    // Only goes if nothing else is in it.
    let _ = std::fs::remove_dir(&old);
    loc.write(default_root)
}

/// Remove the launcher's own files from `dir`; returns the first failure.
fn remove_owned(dir: &Path) -> Option<LocationError> {
    let mut first = None;
    for name in OWNED.iter().chain(&INDEX_FILES).map(OsStr::new) {
        let p = dir.join(name);
        let r = match std::fs::symlink_metadata(&p) {
            Ok(m) if m.is_dir() => std::fs::remove_dir_all(&p),
            Ok(_) => std::fs::remove_file(&p),
            Err(_) => Ok(()),
        };
        if let Err(e) = r {
            first.get_or_insert(io(&p)(e));
        }
    }
    first
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn put(p: PathBuf, s: &str) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, s).unwrap();
    }

    /// A small data folder with one instance that has a world.
    fn data(root: &Path) {
        let java = serde_json::to_string(&root.join("runtimes/j/java.exe")).unwrap();
        put(root.join("settings.json"), &format!("{{\"java_path\":{java},\"accent\":\"#112233\"}}"));
        put(root.join("instances/A/instance.json"), &format!("{{\"id\":\"a\",\"java\":{{\"path\":{java}}}}}"));
        put(root.join("instances/A/minecraft/saves/W/level.dat"), "world");
        put(root.join("instances/B/instance.json"), "{\"id\":\"b\",\"java\":{\"path\":\"C:/Other/java.exe\"}}");
        put(root.join("launcher.db"), "index");
        fs::create_dir_all(root.join("instances/A/minecraft/mods")).unwrap();
    }

    #[test]
    fn move_then_delete_old_copy_then_move_back() {
        let t = tempfile::tempdir().unwrap();
        let (def, new) = (t.path().join("default"), t.path().join("big drive/Cinder"));
        data(&def);
        put(def.join("my notes.txt"), "not ours");
        assert_eq!(resolve(&def).unwrap(), def);
        let target = check_target(&def, &def, &new).unwrap();
        assert_eq!(target, Target { path: new.clone(), kind: TargetKind::New });

        let p = MoveProgress::default();
        move_data(&def, &def, &new, &p).unwrap();
        assert_eq!(p.bytes.load(Ordering::Relaxed), p.total_bytes.load(Ordering::Relaxed));
        assert_eq!(resolve(&def).unwrap(), new);
        assert_eq!(fs::read_to_string(new.join("instances/A/minecraft/saves/W/level.dat")).unwrap(), "world");
        assert!(new.join("instances/A/minecraft/mods").is_dir(), "empty folders too");
        assert!(!new.join("my notes.txt").exists());
        assert!(!new.join("launcher.db").exists() && !new.join(MARKER).exists() && !new.join(POINTER).exists());
        // Java inside the folder follows the move, others stay; the old copy is untouched.
        let get = |f: &str, ptr: &str| {
            let v: serde_json::Value = serde_json::from_slice(&fs::read(new.join(f)).unwrap()).unwrap();
            v.pointer(ptr).unwrap().as_str().unwrap().to_string()
        };
        assert_eq!(Path::new(&get("settings.json", "/java_path")), new.join("runtimes/j/java.exe"));
        assert_eq!(Path::new(&get("instances/A/instance.json", "/java/path")), new.join("runtimes/j/java.exe"));
        assert_eq!(get("instances/B/instance.json", "/java/path"), "C:/Other/java.exe");
        assert_eq!(get("settings.json", "/accent"), "#112233");
        assert!(def.join("instances/A/minecraft/saves/W/level.dat").exists());

        // Going back onto the stale copy is refused until it's deleted.
        assert!(matches!(check_target(&def, &new, &def), Err(LocationError::Refused(_))));
        delete_previous(&def, &new).unwrap();
        assert!(!def.join("instances").exists() && !def.join("launcher.db").exists());
        assert!(def.join("my notes.txt").exists(), "other files are left alone");
        assert_eq!(resolve(&def).unwrap(), new);
        fs::remove_file(def.join("my notes.txt")).unwrap();

        assert_eq!(check_target(&def, &new, &def).unwrap().kind, TargetKind::New);
        move_data(&def, &new, &def, &MoveProgress::default()).unwrap();
        assert_eq!(resolve(&def).unwrap(), def);
        assert_eq!(Location::read(&def).unwrap(), Location { data_dir: None, previous: Some(new.clone()) });
        delete_previous(&def, &def).unwrap();
        assert!(!new.exists());
        assert!(def.join("instances/A/minecraft/saves/W/level.dat").exists());
    }

    #[test]
    fn choosing_a_folder() {
        let t = tempfile::tempdir().unwrap();
        let def = t.path().join("default");
        data(&def);
        let check = |p: &Path| check_target(&def, &def, p);
        assert!(check(&def).is_err());
        assert!(check(&def.join("x")).is_err(), "inside itself");
        assert!(check(Path::new("relative")).is_err());
        // A folder with other things in it gets a subfolder.
        let games = t.path().join("games");
        put(games.join("other.txt"), "x");
        assert_eq!(check(&games).unwrap(), Target { path: games.join(SUBFOLDER), kind: TargetKind::New });
        put(games.join(SUBFOLDER).join("other.txt"), "x");
        assert!(check(&games).is_err());
        // Another data folder is used as it is; an unfinished move is started over.
        let other = t.path().join("other");
        data(&other);
        assert_eq!(check(&other).unwrap().kind, TargetKind::Existing);
        put(other.join(MARKER), "");
        assert_eq!(check(&other).unwrap().kind, TargetKind::New);
    }

    #[test]
    fn missing_or_broken_location_is_an_error() {
        let t = tempfile::tempdir().unwrap();
        Location::switch(t.path(), &t.path().join("gone"), None).unwrap();
        assert!(matches!(resolve(t.path()), Err(LocationError::Missing(_))));
        put(t.path().join(POINTER), "{oops");
        assert!(matches!(resolve(t.path()), Err(LocationError::Broken { .. })));
    }

    #[cfg(windows)]
    #[test]
    fn failed_copy_changes_nothing() {
        use std::os::windows::fs::OpenOptionsExt;
        let t = tempfile::tempdir().unwrap();
        let (def, new) = (t.path().join("default"), t.path().join("new"));
        data(&def);
        // Another program holds a file with no sharing.
        let locked = fs::OpenOptions::new().read(true).share_mode(0).open(def.join("instances/A/minecraft/saves/W/level.dat")).unwrap();
        assert!(move_data(&def, &def, &new, &MoveProgress::default()).is_err());
        drop(locked);
        assert!(!new.exists(), "the half copy is cleaned up");
        assert_eq!(resolve(&def).unwrap(), def);
        assert!(def.join("instances/A/minecraft/saves/W/level.dat").exists());
        move_data(&def, &def, &new, &MoveProgress::default()).unwrap();
    }
}
