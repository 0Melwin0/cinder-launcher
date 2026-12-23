//! `server.properties`: read and change it without losing comments, order or
//! settings we don't know.

use crate::{write_atomic, ServerError};
use std::path::Path;

#[derive(Clone, Debug, Default)]
pub struct Properties {
    lines: Vec<Line>,
}

#[derive(Clone, Debug)]
enum Line {
    /// A comment or blank line, kept as it was.
    Other(String),
    Pair(String, String),
}

impl Properties {
    pub fn parse(text: &str) -> Self {
        let lines = text
            .lines()
            .map(|l| {
                let t = l.trim_start();
                if t.is_empty() || t.starts_with(['#', '!']) {
                    return Line::Other(l.to_string());
                }
                let (k, v) = split(t);
                Line::Pair(unescape(k), unescape(v))
            })
            .collect();
        Self { lines }
    }

    /// A missing file is an empty one: the server fills in its defaults.
    pub fn load(path: &Path) -> Result<Self, ServerError> {
        match std::fs::read(path) {
            Ok(b) => Ok(Self::parse(&String::from_utf8_lossy(&b))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(ServerError::io(path, e)),
        }
    }

    pub fn save(&self, path: &Path) -> Result<(), ServerError> {
        write_atomic(path, self.to_text().as_bytes())
    }

    pub fn to_text(&self) -> String {
        let mut out = String::new();
        for l in &self.lines {
            match l {
                Line::Other(s) => out.push_str(s),
                Line::Pair(k, v) => {
                    out.push_str(&escape(k, true));
                    out.push('=');
                    out.push_str(&escape(v, false));
                }
            }
            out.push('\n');
        }
        out
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.lines.iter().rev().find_map(|l| match l {
            Line::Pair(k, v) if k == key => Some(v.as_str()),
            _ => None,
        })
    }

    pub fn set(&mut self, key: &str, value: &str) {
        let mut found = false;
        for l in &mut self.lines {
            if let Line::Pair(k, v) = l {
                if k == key {
                    *v = value.to_string();
                    found = true;
                }
            }
        }
        if !found {
            self.lines.push(Line::Pair(key.to_string(), value.to_string()));
        }
    }

    pub fn pairs(&self) -> impl Iterator<Item = (&str, &str)> {
        self.lines.iter().filter_map(|l| match l {
            Line::Pair(k, v) => Some((k.as_str(), v.as_str())),
            Line::Other(_) => None,
        })
    }

    pub fn port(&self) -> u16 {
        self.get("server-port").and_then(|p| p.trim().parse().ok()).unwrap_or(25565)
    }

    /// The world's folder. Only a plain name: anything else is refused, since
    /// it is used to find what to back up and replace.
    pub fn world(&self) -> Result<String, ServerError> {
        let name = self.get("level-name").map(str::trim).filter(|n| !n.is_empty()).unwrap_or("world");
        if name.contains(['/', '\\', ':']) || name.starts_with('.') {
            return Err(ServerError::Invalid(format!("The world is set to {name:?}, which isn't a folder inside the server.")));
        }
        Ok(name.to_string())
    }
}

/// Split at the first unescaped `=` or `:`.
fn split(line: &str) -> (&str, &str) {
    let mut escaped = false;
    for (i, c) in line.char_indices() {
        match c {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '=' | ':' => return (line[..i].trim_end(), line[i + 1..].trim_start()),
            _ => {}
        }
    }
    (line.trim_end(), "")
}

fn unescape(s: &str) -> String {
    let mut out = String::new();
    let mut units: Vec<u16> = Vec::new();
    let mut it = s.chars();
    let flush = |units: &mut Vec<u16>, out: &mut String| {
        if !units.is_empty() {
            out.push_str(&String::from_utf16_lossy(units));
            units.clear();
        }
    };
    while let Some(c) = it.next() {
        if c == '\\' {
            match it.next() {
                Some('u') => {
                    let hex: String = it.by_ref().take(4).collect();
                    // Surrogate pairs arrive as two escapes in a row.
                    if let Ok(u) = u16::from_str_radix(&hex, 16) {
                        units.push(u);
                    }
                    continue;
                }
                next => {
                    flush(&mut units, &mut out);
                    match next {
                        Some('n') => out.push('\n'),
                        Some('t') => out.push('\t'),
                        Some('r') => out.push('\r'),
                        Some(c) => out.push(c),
                        None => {}
                    }
                }
            }
        } else {
            flush(&mut units, &mut out);
            out.push(c);
        }
    }
    flush(&mut units, &mut out);
    out
}

/// Written as Java writes it; non-ASCII as `\uXXXX`, which every version reads.
fn escape(s: &str, key: bool) -> String {
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            ' ' if key || i == 0 => out.push_str("\\ "),
            '=' | ':' | '#' | '!' => {
                out.push('\\');
                out.push(c);
            }
            ' '..='~' => out.push(c),
            c => {
                let mut b = [0; 2];
                for u in c.encode_utf16(&mut b) {
                    out.push_str(&format!("\\u{u:04X}"));
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_everything_else() {
        let src = "#Minecraft server properties\n#Tue Dec 22\nlevel-seed=\nserver-port=25565\nmystery-setting=x\\:y\\=z\n";
        let mut p = Properties::parse(src);
        assert_eq!((p.get("mystery-setting"), p.get("level-seed"), p.port()), (Some("x:y=z"), Some(""), 25565));
        assert_eq!(p.to_text(), src);
        p.set("server-port", "25570");
        p.set("motd", "§aHé 🔥\nline: 2");
        let text = p.to_text();
        assert!(text.is_ascii() && text.starts_with("#Minecraft server properties\n"), "{text}");
        let again = Properties::parse(&text);
        assert_eq!((again.port(), again.get("motd")), (25570, Some("§aHé 🔥\nline: 2")));
        assert_eq!(again.get("mystery-setting"), Some("x:y=z"));
    }

    #[test]
    fn world_stays_inside() {
        assert_eq!(Properties::default().world().unwrap(), "world");
        for bad in ["../x", "C:\\x", "a/b", ".."] {
            let mut p = Properties::default();
            p.set("level-name", bad);
            assert!(p.world().is_err(), "{bad}");
        }
    }
}
