//! The player's saved skins: PNG files plus `library.json` in `<data>/skins`.
//! Shared by all accounts. A skin is identified by its pixels, so the same
//! picture saved by another program (or by Mojang) isn't stored twice.

use crate::skins::{check_skin_png, SkinVariant};
use crate::AuthError;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

const INDEX: &str = "library.json";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedSkin {
    /// SHA-256 of the pixels; also the file name.
    pub id: String,
    pub name: String,
    pub variant: SkinVariant,
    pub added_at: u64,
    #[serde(default)]
    pub last_worn: Option<u64>,
    /// Address Mojang serves this skin from, once it has been worn.
    #[serde(default)]
    pub texture: Option<String>,
}

pub struct SkinLibrary {
    dir: PathBuf,
    lock: Mutex<()>,
}

fn bad(detail: impl std::fmt::Display) -> AuthError {
    AuthError::Skin(detail.to_string())
}

fn io(path: &Path) -> impl FnOnce(std::io::Error) -> AuthError + '_ {
    move |e| AuthError::Skin(format!("Skin library: {}: {e}", path.display()))
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Decode to RGBA (8 bits), invisible pixels cleared.
fn pixels(bytes: &[u8]) -> Result<Vec<u8>, AuthError> {
    check_skin_png(bytes)?;
    let mut d = png::Decoder::new(std::io::Cursor::new(bytes));
    d.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16 | png::Transformations::ALPHA);
    let mut r = d.read_info().map_err(bad)?;
    let mut buf = vec![0; r.output_buffer_size().ok_or_else(|| bad("The image is too large"))?];
    let info = r.next_frame(&mut buf).map_err(bad)?;
    buf.truncate(info.buffer_size());
    let mut rgba = match info.color_type {
        png::ColorType::Rgba => buf,
        png::ColorType::GrayscaleAlpha => buf.as_chunks::<2>().0.iter().flat_map(|p| [p[0], p[0], p[0], p[1]]).collect(),
        other => return Err(bad(format!("Unsupported colours ({other:?})"))),
    };
    for p in rgba.as_chunks_mut::<4>().0.iter_mut().filter(|p| p[3] == 0) {
        p.fill(0);
    }
    Ok(rgba)
}

fn id_of(rgba: &[u8]) -> String {
    Sha256::digest(rgba).iter().map(|b| format!("{b:02x}")).collect()
}

/// Slim skins leave the fourth column of the right arm's back empty.
fn guess_variant(rgba: &[u8]) -> SkinVariant {
    let tall = rgba.len() == 64 * 64 * 4;
    let empty = |x: usize, y: usize| rgba[(y * 64 + x) * 4 + 3] == 0;
    if tall && (20..32).all(|y| empty(54, y) && empty(55, y)) {
        SkinVariant::Slim
    } else {
        SkinVariant::Classic
    }
}

fn clean_name(name: &str) -> String {
    let n: String = name.trim().chars().filter(|c| !c.is_control()).take(60).collect();
    if n.is_empty() { "Skin".into() } else { n }
}

impl SkinLibrary {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into(), lock: Mutex::new(()) }
    }

    fn file(&self, id: &str) -> PathBuf {
        self.dir.join(format!("{id}.png"))
    }

    fn load(&self) -> Result<Vec<SavedSkin>, AuthError> {
        let path = self.dir.join(INDEX);
        match std::fs::read(&path) {
            Ok(b) => match serde_json::from_slice::<Vec<SavedSkin>>(&b) {
                Ok(mut v) => {
                    v.retain(|s| self.file(&s.id).is_file());
                    Ok(v)
                }
                // The pictures are what matters: list them again.
                Err(e) => {
                    tracing::warn!(error = %e, "skin library index is damaged; rebuilding it");
                    let _ = std::fs::rename(&path, self.dir.join("library.json.broken"));
                    self.rebuild()
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => self.rebuild(),
            Err(e) => Err(io(&path)(e)),
        }
    }

    fn rebuild(&self) -> Result<Vec<SavedSkin>, AuthError> {
        let mut v = Vec::new();
        for e in std::fs::read_dir(&self.dir).into_iter().flatten().flatten() {
            let path = e.path();
            let Some(rgba) = std::fs::read(&path).ok().and_then(|b| pixels(&b).ok()) else { continue };
            let id = id_of(&rgba);
            if path == self.file(&id) {
                v.push(SavedSkin { id, name: "Skin".into(), variant: guess_variant(&rgba), added_at: now(), last_worn: None, texture: None });
            }
        }
        if !v.is_empty() {
            self.save(&v)?;
        }
        Ok(v)
    }

    fn save(&self, v: &[SavedSkin]) -> Result<(), AuthError> {
        let path = self.dir.join(INDEX);
        self.write(&path, &serde_json::to_vec_pretty(v).expect("serializable"))
    }

    fn write(&self, path: &Path, bytes: &[u8]) -> Result<(), AuthError> {
        std::fs::create_dir_all(&self.dir).map_err(io(&self.dir))?;
        let tmp = path.with_extension("tmp");
        std::fs::write(&tmp, bytes).map_err(io(&tmp))?;
        std::fs::rename(&tmp, path).map_err(io(path))
    }

    /// Newest (worn or added) first.
    pub fn list(&self) -> Result<Vec<SavedSkin>, AuthError> {
        let _g = self.lock.lock().unwrap();
        let mut v = self.load()?;
        v.sort_by_key(|s| std::cmp::Reverse(s.last_worn.unwrap_or(0).max(s.added_at)));
        Ok(v)
    }

    pub fn png(&self, id: &str) -> Result<Vec<u8>, AuthError> {
        let _g = self.lock.lock().unwrap();
        self.find(&self.load()?, id)?;
        let f = self.file(id);
        std::fs::read(&f).map_err(io(&f))
    }

    fn find(&self, v: &[SavedSkin], id: &str) -> Result<usize, AuthError> {
        v.iter().position(|s| s.id == id).ok_or_else(|| bad("This skin is no longer in the library"))
    }

    /// Save a skin. One that's already there is returned unchanged. Without a
    /// `variant` the arm style is read from the picture.
    pub fn add(&self, bytes: &[u8], name: &str, variant: Option<SkinVariant>) -> Result<SavedSkin, AuthError> {
        let rgba = pixels(bytes)?;
        let _g = self.lock.lock().unwrap();
        let mut v = self.load()?;
        let id = id_of(&rgba);
        if let Some(s) = v.iter().find(|s| s.id == id) {
            return Ok(s.clone());
        }
        self.write(&self.file(&id), bytes)?;
        let variant = variant.unwrap_or_else(|| guess_variant(&rgba));
        let s = SavedSkin { id, name: clean_name(name), variant, added_at: now(), last_worn: None, texture: None };
        v.push(s.clone());
        self.save(&v)?;
        Ok(s)
    }

    pub fn update(&self, id: &str, name: Option<&str>, variant: Option<SkinVariant>) -> Result<(), AuthError> {
        self.edit(id, |s| {
            if let Some(n) = name {
                s.name = clean_name(n);
            }
            if let Some(v) = variant {
                s.variant = v;
            }
        })
    }

    fn edit(&self, id: &str, f: impl FnOnce(&mut SavedSkin)) -> Result<(), AuthError> {
        let _g = self.lock.lock().unwrap();
        let mut v = self.load()?;
        let i = self.find(&v, id)?;
        f(&mut v[i]);
        self.save(&v)
    }

    pub fn remove(&self, id: &str) -> Result<(), AuthError> {
        let _g = self.lock.lock().unwrap();
        let mut v = self.load()?;
        let i = self.find(&v, id)?;
        let f = self.file(id);
        std::fs::remove_file(&f).map_err(io(&f))?;
        v.remove(i);
        self.save(&v)
    }

    /// Note that an account wears the skin served at `texture`. False = that
    /// skin isn't saved yet.
    pub fn seen(&self, texture: &str, variant: &SkinVariant) -> Result<bool, AuthError> {
        let _g = self.lock.lock().unwrap();
        let mut v = self.load()?;
        let Some(s) = v.iter_mut().find(|s| s.texture.as_deref() == Some(texture)) else { return Ok(false) };
        if s.variant != *variant {
            s.variant = variant.clone();
            self.save(&v)?;
        }
        Ok(true)
    }

    /// Link a saved skin to the address Mojang serves it from. Mojang may
    /// re-encode the file, so this is what recognises it later.
    pub fn worn(&self, id: &str, texture: &str) -> Result<(), AuthError> {
        self.edit(id, |s| {
            s.texture = Some(texture.into());
            s.last_worn = Some(now());
        })
    }
}

/// The https address of a skin or cape picture; `None` if it isn't Mojang's.
pub fn texture_url(url: &str) -> Option<String> {
    let rest = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://"))?;
    let hash = rest.strip_prefix("textures.minecraft.net/texture/")?;
    (!hash.is_empty() && hash.chars().all(|c| c.is_ascii_alphanumeric())).then(|| format!("https://{rest}"))
}

impl crate::Accounts {
    /// Download a skin or cape picture from Mojang's texture server.
    pub async fn texture(&self, url: &str) -> Result<Vec<u8>, AuthError> {
        let step = "skin picture";
        let url = texture_url(url).ok_or_else(|| AuthError::BadResponse { step, detail: "not a Minecraft texture address".into() })?;
        let r = self.http.get(url).send().await.map_err(|source| AuthError::Network { step, source })?;
        if !r.status().is_success() {
            return Err(AuthError::Http { step, status: r.status().as_u16(), detail: "the picture isn't available".into() });
        }
        let b = r.bytes().await.map_err(|source| AuthError::Network { step, source })?;
        Ok(b.to_vec())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn skin(h: u32, fill: impl Fn(u32, u32) -> [u8; 4], level: png::Compression) -> Vec<u8> {
        let mut out = Vec::new();
        let mut e = png::Encoder::new(&mut out, 64, h);
        e.set_color(png::ColorType::Rgba);
        e.set_depth(png::BitDepth::Eight);
        e.set_compression(level);
        let data: Vec<u8> = (0..h).flat_map(|y| (0..64).map(move |x| (x, y))).flat_map(|(x, y)| fill(x, y)).collect();
        e.write_header().unwrap().write_image_data(&data).unwrap();
        out
    }
    fn slim(x: u32, y: u32) -> [u8; 4] {
        if (54..56).contains(&x) && (20..32).contains(&y) { [9, 9, 9, 0] } else { [x as u8, y as u8, 7, 255] }
    }

    #[test]
    fn same_picture_is_saved_once() {
        let t = tempfile::tempdir().unwrap();
        let lib = SkinLibrary::new(t.path().join("skins"));
        assert!(lib.list().unwrap().is_empty());
        assert!(!t.path().join("skins").exists(), "looking creates nothing");
        let a = lib.add(&skin(64, slim, png::Compression::High), "  Fox  ", None).unwrap();
        assert_eq!((a.name.as_str(), &a.variant), ("Fox", &SkinVariant::Slim));
        // Other compression, other colour under invisible pixels: same skin.
        let again = |x, y| if slim(x, y)[3] == 0 { [0, 0, 0, 0] } else { slim(x, y) };
        assert_eq!(lib.add(&skin(64, again, png::Compression::Fast), "Other", None).unwrap(), a);
        let old = lib.add(&skin(32, |x, _| [x as u8, 0, 0, 255], png::Compression::Fast), "", None).unwrap();
        assert_eq!((old.name.as_str(), &old.variant), ("Skin", &SkinVariant::Classic));
        assert_eq!(lib.list().unwrap().len(), 2);
        assert!(lib.add(b"nope", "x", None).is_err());
    }

    #[test]
    fn worn_edit_remove() {
        let t = tempfile::tempdir().unwrap();
        let lib = SkinLibrary::new(t.path());
        let a = lib.add(&skin(64, slim, png::Compression::Fast), "A", None).unwrap();
        let url = "http://textures.minecraft.net/texture/abc";
        assert!(!lib.seen(url, &SkinVariant::Slim).unwrap());
        lib.worn(&a.id, url).unwrap();
        assert!(lib.seen(url, &SkinVariant::Classic).unwrap());
        lib.update(&a.id, Some("B"), None).unwrap();
        let s = lib.list().unwrap().remove(0);
        assert_eq!((s.name.as_str(), &s.variant), ("B", &SkinVariant::Classic));
        assert!(lib.png("../library").is_err() && lib.remove("../library").is_err());
        lib.remove(&a.id).unwrap();
        assert!(lib.list().unwrap().is_empty() && lib.png(&a.id).is_err());
    }

    #[test]
    fn damaged_index_keeps_the_skins() {
        let t = tempfile::tempdir().unwrap();
        let lib = SkinLibrary::new(t.path());
        let a = lib.add(&skin(64, slim, png::Compression::Fast), "A", None).unwrap();
        std::fs::write(t.path().join(INDEX), b"{oops").unwrap();
        assert_eq!(lib.list().unwrap()[0].id, a.id);
        assert!(t.path().join("library.json.broken").exists());
    }

    #[test]
    fn only_mojang_textures() {
        assert_eq!(texture_url("http://textures.minecraft.net/texture/ab12").as_deref(), Some("https://textures.minecraft.net/texture/ab12"));
        for bad in ["http://textures.minecraft.net.evil.com/texture/a", "https://evil.com/texture/a", "http://textures.minecraft.net/texture/../x", "file:///x", "http://textures.minecraft.net/texture/"] {
            assert!(texture_url(bad).is_none(), "{bad}");
        }
    }
}
