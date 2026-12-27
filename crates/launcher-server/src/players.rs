//! The server's player lists: `whitelist.json`, `ops.json` and
//! `banned-players.json`. A running server owns these files; change them with
//! console commands then.

use crate::{write_atomic, ServerError};
use serde::Serialize;
use serde_json::{json, Value};
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum List {
    Whitelist,
    Ops,
    Banned,
}

impl List {
    fn file(self) -> &'static str {
        match self {
            List::Whitelist => "whitelist.json",
            List::Ops => "ops.json",
            List::Banned => "banned-players.json",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Lists {
    pub whitelist: Vec<String>,
    pub ops: Vec<String>,
    pub banned: Vec<String>,
}

fn load(dir: &Path, list: List) -> Result<Vec<Value>, ServerError> {
    let path = dir.join(list.file());
    match std::fs::read(&path) {
        Ok(b) if b.iter().all(u8::is_ascii_whitespace) => Ok(vec![]),
        // Never replace a file we can't read with an emptier one.
        Ok(b) => serde_json::from_slice(&b).map_err(|e| ServerError::Invalid(format!("{} can't be read: {e}", list.file()))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(vec![]),
        Err(e) => Err(ServerError::io(path, e)),
    }
}

fn is(v: &Value, name: &str) -> bool {
    v["name"].as_str().is_some_and(|n| n.eq_ignore_ascii_case(name))
}

pub fn lists(dir: &Path) -> Lists {
    let names = |l| load(dir, l).unwrap_or_default().iter().filter_map(|v| v["name"].as_str().map(str::to_string)).collect();
    Lists { whitelist: names(List::Whitelist), ops: names(List::Ops), banned: names(List::Banned) }
}

/// `uuid` with or without dashes; `now` in `yyyy-MM-dd HH:mm:ss Z`.
pub fn add(dir: &Path, list: List, name: &str, uuid: &str, now: &str) -> Result<(), ServerError> {
    let mut all = load(dir, list)?;
    if all.iter().any(|v| is(v, name)) {
        return Ok(());
    }
    let uuid = dashed(uuid);
    all.push(match list {
        List::Whitelist => json!({ "uuid": uuid, "name": name }),
        List::Ops => json!({ "uuid": uuid, "name": name, "level": 4, "bypassesPlayerLimit": false }),
        List::Banned => json!({ "uuid": uuid, "name": name, "created": now, "source": "Server", "expires": "forever", "reason": "Banned by an operator." }),
    });
    save(dir, list, &all)
}

pub fn remove(dir: &Path, list: List, name: &str) -> Result<(), ServerError> {
    let mut all = load(dir, list)?;
    all.retain(|v| !is(v, name));
    save(dir, list, &all)
}

fn save(dir: &Path, list: List, all: &[Value]) -> Result<(), ServerError> {
    write_atomic(&dir.join(list.file()), &serde_json::to_vec_pretty(all).expect("serializable"))
}

fn dashed(uuid: &str) -> String {
    let u: String = uuid.chars().filter(|c| *c != '-').collect();
    if u.len() != 32 || !u.is_ascii() {
        return uuid.to_string();
    }
    format!("{}-{}-{}-{}-{}", &u[..8], &u[8..12], &u[12..16], &u[16..20], &u[20..])
}

/// A player name safe to put into a console command. A Bedrock player's has a
/// dot in front (Floodgate does that).
pub fn check_name(name: &str) -> Result<(), ServerError> {
    let plain = name.strip_prefix('.').unwrap_or(name);
    if (1..=16).contains(&plain.len()) && plain.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
        Ok(())
    } else {
        Err(ServerError::Invalid(format!("{name:?} isn't a player name: use letters, digits and _, up to 16.")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn add_and_remove() {
        let d = tempfile::tempdir().unwrap();
        let now = "2026-12-23 10:00:00 +0000";
        for l in [List::Whitelist, List::Ops, List::Banned] {
            add(d.path(), l, "Steve", "853c80ef3c3749fdaa49938b674adae6", now).unwrap();
            add(d.path(), l, "steve", "x", now).unwrap();
        }
        assert_eq!(lists(d.path()), Lists { whitelist: vec!["Steve".into()], ops: vec!["Steve".into()], banned: vec!["Steve".into()] });
        let ops: Value = serde_json::from_slice(&std::fs::read(d.path().join("ops.json")).unwrap()).unwrap();
        assert_eq!((ops[0]["uuid"].as_str(), ops[0]["level"].as_i64()), (Some("853c80ef-3c37-49fd-aa49-938b674adae6"), Some(4)));
        remove(d.path(), List::Ops, "STEVE").unwrap();
        assert!(lists(d.path()).ops.is_empty());
        std::fs::write(d.path().join("ops.json"), "{broken").unwrap();
        assert!(add(d.path(), List::Ops, "Alex", "x", now).is_err(), "a damaged list isn't thrown away");
    }

    #[test]
    fn names_cannot_carry_commands() {
        assert!(check_name("Steve_1").is_ok() && check_name(".Steve_1").is_ok());
        for bad in ["", ".", "..a", "a.b", "a b", "x\nstop", "@a", "seventeen_letters"] {
            assert!(check_name(bad).is_err(), "{bad:?}");
        }
    }
}
