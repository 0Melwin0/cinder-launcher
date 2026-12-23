//! The multiplayer server list (`servers.dat`) and a status ping.

use crate::{nbt, nbt::Tag, SavesError};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Server {
    pub name: String,
    pub ip: String,
    /// Base64 PNG the game cached from the server.
    #[serde(default)]
    pub icon: Option<String>,
    /// Server resource packs: `None` = ask, `true` = accept, `false` = refuse.
    #[serde(default)]
    pub accept_textures: Option<bool>,
}

fn read_root(game_dir: &Path) -> Result<Option<(String, Tag)>, SavesError> {
    let path = game_dir.join("servers.dat");
    match std::fs::read(&path) {
        Ok(b) => Ok(Some(nbt::read(&b).map_err(|e| SavesError::Invalid(format!("servers.dat: {e}")))?)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(SavesError::io(&path, e)),
    }
}

fn entries(root: &Tag) -> Vec<Tag> {
    match root.get("servers") {
        Some(Tag::List(_, v)) => v.clone(),
        _ => vec![],
    }
}

fn to_server(t: &Tag) -> Server {
    Server {
        name: t.get("name").and_then(Tag::as_str).unwrap_or("Minecraft Server").to_string(),
        ip: t.get("ip").and_then(Tag::as_str).unwrap_or("").to_string(),
        icon: t.get("icon").and_then(Tag::as_str).map(str::to_string).filter(|s| !s.is_empty()),
        accept_textures: t.get("acceptTextures").and_then(Tag::as_i64).map(|v| v != 0),
    }
}

pub fn list_servers(game_dir: &Path) -> Result<Vec<Server>, SavesError> {
    Ok(read_root(game_dir)?.map(|(_, root)| entries(&root).iter().map(to_server).collect()).unwrap_or_default())
}

/// Write the list. Fields the launcher doesn't know are kept for servers
/// that already existed (matched by address, then by position). The old file
/// is kept as `servers.dat_old`, as the game itself does.
pub fn save_servers(game_dir: &Path, servers: &[Server]) -> Result<(), SavesError> {
    for s in servers {
        if s.ip.trim().is_empty() {
            return Err(SavesError::Invalid(format!("{} has no address", s.name)));
        }
    }
    let (name, mut root) = read_root(game_dir)?.unwrap_or_else(|| (String::new(), Tag::Compound(vec![])));
    let old = entries(&root);
    let list = servers
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let mut t = old
                .iter()
                .find(|o| o.get("ip").and_then(Tag::as_str) == Some(s.ip.as_str()))
                .or(old.get(i).filter(|o| to_server(o).name == s.name))
                .cloned()
                .unwrap_or(Tag::Compound(vec![]));
            t.set("name", Tag::String(s.name.trim().to_string()));
            t.set("ip", Tag::String(s.ip.trim().to_string()));
            match s.accept_textures {
                Some(v) => t.set("acceptTextures", Tag::Byte(v as i8)),
                None => t.remove("acceptTextures"),
            }
            t
        })
        .collect();
    root.set("servers", Tag::List(10, list));
    let bytes = nbt::write(&name, &root, false).map_err(|e| SavesError::Invalid(e.to_string()))?;
    let path = game_dir.join("servers.dat");
    std::fs::create_dir_all(game_dir).map_err(|e| SavesError::io(game_dir, e))?;
    if path.exists() {
        let _ = std::fs::copy(&path, game_dir.join("servers.dat_old"));
    }
    let tmp = game_dir.join("servers.dat.tmp");
    std::fs::write(&tmp, bytes).map_err(|e| SavesError::io(&tmp, e))?;
    std::fs::rename(&tmp, &path).map_err(|e| SavesError::io(&path, e))
}

#[derive(Clone, Debug, Serialize)]
pub struct ServerStatus {
    pub online: i64,
    pub max: i64,
    pub version: String,
    /// Message of the day, formatting codes removed.
    pub motd: String,
    pub latency_ms: u64,
    pub icon: Option<String>,
}

/// Split `host[:port]` (IPv6 in brackets).
fn split_address(address: &str) -> Result<(String, u16), SavesError> {
    let a = address.trim();
    let bad = || SavesError::Invalid(format!("not a server address: {address}"));
    if let Some(rest) = a.strip_prefix('[') {
        let (host, tail) = rest.split_once(']').ok_or_else(bad)?;
        let port = match tail.strip_prefix(':') {
            Some(p) => p.parse().map_err(|_| bad())?,
            None => 25565,
        };
        return Ok((host.to_string(), port));
    }
    match a.rsplit_once(':') {
        Some((h, p)) if !h.contains(':') => Ok((h.to_string(), p.parse().map_err(|_| bad())?)),
        _ if !a.is_empty() => Ok((a.to_string(), 25565)),
        _ => Err(bad()),
    }
}

fn put_varint(out: &mut Vec<u8>, mut v: u32) {
    loop {
        if v & !0x7F == 0 {
            out.push(v as u8);
            return;
        }
        out.push((v as u8 & 0x7F) | 0x80);
        v >>= 7;
    }
}

async fn read_varint(s: &mut tokio::net::TcpStream) -> Result<u32, SavesError> {
    let mut v = 0u32;
    for i in 0..5 {
        let b = s.read_u8().await.map_err(|e| SavesError::Network(e.to_string()))?;
        v |= ((b & 0x7F) as u32) << (7 * i);
        if b & 0x80 == 0 {
            return Ok(v);
        }
    }
    Err(SavesError::Network("bad reply from server".into()))
}

fn packet(id: u8, body: &[u8]) -> Vec<u8> {
    let mut inner = Vec::with_capacity(body.len() + 1);
    put_varint(&mut inner, id as u32);
    inner.extend_from_slice(body);
    let mut out = Vec::new();
    put_varint(&mut out, inner.len() as u32);
    out.extend(inner);
    out
}

fn plain_text(v: &serde_json::Value) -> String {
    let mut s = match v {
        serde_json::Value::String(t) => t.clone(),
        serde_json::Value::Object(o) => {
            let mut t = o.get("text").and_then(|x| x.as_str()).unwrap_or("").to_string();
            if let Some(serde_json::Value::Array(extra)) = o.get("extra") {
                for e in extra {
                    t.push_str(&plain_text(e));
                }
            }
            t
        }
        serde_json::Value::Array(a) => a.iter().map(plain_text).collect(),
        _ => String::new(),
    };
    // Remove § formatting codes.
    while let Some(i) = s.find('§') {
        let end = s[i..].char_indices().nth(2).map(|(n, _)| i + n).unwrap_or(s.len());
        s.replace_range(i..end, "");
    }
    s
}

/// Ask a server for its status (the same request the game's server list
/// makes). Addresses that only work through a DNS SRV record are not
/// followed, so such a server shows as unreachable.
pub async fn ping(address: &str) -> Result<ServerStatus, SavesError> {
    let (host, port) = split_address(address)?;
    let run = async {
        let started = Instant::now();
        let mut s = tokio::net::TcpStream::connect((host.as_str(), port)).await.map_err(|e| SavesError::Network(e.to_string()))?;
        let mut hs = Vec::new();
        put_varint(&mut hs, u32::MAX); // protocol -1: "just asking"
        put_varint(&mut hs, host.len() as u32);
        hs.extend_from_slice(host.as_bytes());
        hs.extend_from_slice(&port.to_be_bytes());
        put_varint(&mut hs, 1); // next state: status
        let mut out = packet(0, &hs);
        out.extend(packet(0, &[]));
        s.write_all(&out).await.map_err(|e| SavesError::Network(e.to_string()))?;
        let len = read_varint(&mut s).await? as usize;
        if len > 4 * 1024 * 1024 {
            return Err(SavesError::Network("reply too large".into()));
        }
        let mut buf = vec![0; len];
        s.read_exact(&mut buf).await.map_err(|e| SavesError::Network(e.to_string()))?;
        let latency = started.elapsed().as_millis() as u64;
        // Packet id, then a length-prefixed JSON string.
        let mut i = 0;
        let mut skip_varint = |b: &[u8]| -> Option<u32> {
            let mut v = 0u32;
            for n in 0..5 {
                let byte = *b.get(i)?;
                i += 1;
                v |= ((byte & 0x7F) as u32) << (7 * n);
                if byte & 0x80 == 0 {
                    return Some(v);
                }
            }
            None
        };
        let bad = || SavesError::Network("bad reply from server".into());
        skip_varint(&buf).ok_or_else(bad)?;
        let n = skip_varint(&buf).ok_or_else(bad)? as usize;
        let json = buf.get(i..i + n).ok_or_else(bad)?;
        let v: serde_json::Value = serde_json::from_slice(json).map_err(|_| bad())?;
        Ok(ServerStatus {
            online: v["players"]["online"].as_i64().unwrap_or(0),
            max: v["players"]["max"].as_i64().unwrap_or(0),
            version: v["version"]["name"].as_str().unwrap_or("").to_string(),
            motd: plain_text(&v["description"]),
            latency_ms: latency,
            icon: v["favicon"].as_str().map(|f| f.trim_start_matches("data:image/png;base64,").to_string()),
        })
    };
    tokio::time::timeout(Duration::from_secs(5), run).await.map_err(|_| SavesError::Network("no answer within 5 seconds".into()))?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        assert_eq!(split_address("mc.example.net").unwrap(), ("mc.example.net".into(), 25565));
        assert_eq!(split_address("1.2.3.4:25570").unwrap(), ("1.2.3.4".into(), 25570));
        assert_eq!(split_address("[::1]:25566").unwrap(), ("::1".into(), 25566));
        assert!(split_address("host:notaport").is_err());
    }

    #[test]
    fn motd_text() {
        let v = serde_json::json!({"text": "§aHello ", "extra": [{"text": "§lworld"}, "!"]});
        assert_eq!(plain_text(&v), "Hello world!");
    }
}
