//! Minecraft's NBT format: read and write, plain or gzip-compressed.
//! Strings use Java's "modified UTF-8". Only what the launcher touches is
//! interpreted; everything else is kept as-is so a file can be written back
//! unchanged apart from the edited fields.

use std::io::{Read, Write};

#[derive(Clone, Debug, PartialEq)]
pub enum Tag {
    Byte(i8),
    Short(i16),
    Int(i32),
    Long(i64),
    Float(f32),
    Double(f64),
    ByteArray(Vec<i8>),
    String(String),
    /// Element type id and the elements (all of that type).
    List(u8, Vec<Tag>),
    Compound(Vec<(String, Tag)>),
    IntArray(Vec<i32>),
    LongArray(Vec<i64>),
}

#[derive(Debug, thiserror::Error)]
pub enum NbtError {
    #[error("the file ends too early")]
    Eof,
    #[error("unknown NBT tag type {0}")]
    BadType(u8),
    #[error("the data is nested too deeply")]
    TooDeep,
    #[error("the root is not a compound")]
    NotCompound,
    #[error("{0}")]
    Io(#[from] std::io::Error),
}

impl Tag {
    pub fn id(&self) -> u8 {
        match self {
            Tag::Byte(_) => 1,
            Tag::Short(_) => 2,
            Tag::Int(_) => 3,
            Tag::Long(_) => 4,
            Tag::Float(_) => 5,
            Tag::Double(_) => 6,
            Tag::ByteArray(_) => 7,
            Tag::String(_) => 8,
            Tag::List(..) => 9,
            Tag::Compound(_) => 10,
            Tag::IntArray(_) => 11,
            Tag::LongArray(_) => 12,
        }
    }

    /// A field of a compound.
    pub fn get(&self, key: &str) -> Option<&Tag> {
        match self {
            Tag::Compound(items) => items.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    /// Set (or add) a field of a compound.
    pub fn set(&mut self, key: &str, value: Tag) {
        if let Tag::Compound(items) = self {
            match items.iter_mut().find(|(k, _)| k == key) {
                Some((_, v)) => *v = value,
                None => items.push((key.to_string(), value)),
            }
        }
    }

    pub fn remove(&mut self, key: &str) {
        if let Tag::Compound(items) = self {
            items.retain(|(k, _)| k != key);
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Tag::String(s) => Some(s),
            _ => None,
        }
    }

    /// Any integer type as i64.
    pub fn as_i64(&self) -> Option<i64> {
        match *self {
            Tag::Byte(v) => Some(v as i64),
            Tag::Short(v) => Some(v as i64),
            Tag::Int(v) => Some(v as i64),
            Tag::Long(v) => Some(v),
            _ => None,
        }
    }
}

/// Parse NBT, gzip or plain (detected). Returns the root's name and value.
pub fn read(bytes: &[u8]) -> Result<(String, Tag), NbtError> {
    let data;
    let bytes = if bytes.starts_with(&[0x1f, 0x8b]) {
        let mut out = Vec::new();
        flate2::read::GzDecoder::new(bytes).take(256 * 1024 * 1024).read_to_end(&mut out)?;
        data = out;
        &data[..]
    } else {
        bytes
    };
    let mut r = Reader { b: bytes, pos: 0 };
    let ty = r.u8()?;
    if ty != 10 {
        return Err(NbtError::NotCompound);
    }
    let name = r.string()?;
    let root = r.payload(10, 0)?;
    Ok((name, root))
}

/// Serialize a root compound, optionally gzip-compressed.
pub fn write(name: &str, root: &Tag, gzip: bool) -> Result<Vec<u8>, NbtError> {
    let mut out = Vec::new();
    out.push(10);
    put_string(&mut out, name);
    put_payload(&mut out, root);
    if gzip {
        let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        enc.write_all(&out)?;
        Ok(enc.finish()?)
    } else {
        Ok(out)
    }
}

struct Reader<'a> {
    b: &'a [u8],
    pos: usize,
}

impl Reader<'_> {
    fn take(&mut self, n: usize) -> Result<&[u8], NbtError> {
        let end = self.pos.checked_add(n).ok_or(NbtError::Eof)?;
        let s = self.b.get(self.pos..end).ok_or(NbtError::Eof)?;
        self.pos = end;
        Ok(s)
    }
    fn u8(&mut self) -> Result<u8, NbtError> {
        Ok(self.take(1)?[0])
    }
    fn i16(&mut self) -> Result<i16, NbtError> {
        Ok(i16::from_be_bytes(self.take(2)?.try_into().unwrap()))
    }
    fn i32(&mut self) -> Result<i32, NbtError> {
        Ok(i32::from_be_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn i64(&mut self) -> Result<i64, NbtError> {
        Ok(i64::from_be_bytes(self.take(8)?.try_into().unwrap()))
    }
    /// A length that must fit in what's left (each element at least `unit` bytes).
    fn len(&mut self, unit: usize) -> Result<usize, NbtError> {
        let n = self.i32()?.max(0) as usize;
        if n.saturating_mul(unit) > self.b.len() - self.pos {
            return Err(NbtError::Eof);
        }
        Ok(n)
    }
    fn string(&mut self) -> Result<String, NbtError> {
        let n = u16::from_be_bytes(self.take(2)?.try_into().unwrap()) as usize;
        Ok(decode_mutf8(self.take(n)?))
    }
    fn payload(&mut self, ty: u8, depth: usize) -> Result<Tag, NbtError> {
        if depth > 512 {
            return Err(NbtError::TooDeep);
        }
        Ok(match ty {
            1 => Tag::Byte(self.u8()? as i8),
            2 => Tag::Short(self.i16()?),
            3 => Tag::Int(self.i32()?),
            4 => Tag::Long(self.i64()?),
            5 => Tag::Float(f32::from_bits(self.i32()? as u32)),
            6 => Tag::Double(f64::from_bits(self.i64()? as u64)),
            7 => {
                let n = self.len(1)?;
                Tag::ByteArray(self.take(n)?.iter().map(|&b| b as i8).collect())
            }
            8 => Tag::String(self.string()?),
            9 => {
                let elem = self.u8()?;
                let n = self.len(if elem == 0 { 0 } else { 1 })?;
                let mut v = Vec::with_capacity(n.min(65536));
                for _ in 0..n {
                    v.push(self.payload(elem, depth + 1)?);
                }
                Tag::List(elem, v)
            }
            10 => {
                let mut items = Vec::new();
                loop {
                    let t = self.u8()?;
                    if t == 0 {
                        break;
                    }
                    let name = self.string()?;
                    items.push((name, self.payload(t, depth + 1)?));
                }
                Tag::Compound(items)
            }
            11 => {
                let n = self.len(4)?;
                Tag::IntArray((0..n).map(|_| self.i32()).collect::<Result<_, _>>()?)
            }
            12 => {
                let n = self.len(8)?;
                Tag::LongArray((0..n).map(|_| self.i64()).collect::<Result<_, _>>()?)
            }
            t => return Err(NbtError::BadType(t)),
        })
    }
}

fn put_string(out: &mut Vec<u8>, s: &str) {
    let b = encode_mutf8(s);
    let n = b.len().min(u16::MAX as usize);
    out.extend_from_slice(&(n as u16).to_be_bytes());
    out.extend_from_slice(&b[..n]);
}

fn put_payload(out: &mut Vec<u8>, t: &Tag) {
    match t {
        Tag::Byte(v) => out.push(*v as u8),
        Tag::Short(v) => out.extend_from_slice(&v.to_be_bytes()),
        Tag::Int(v) => out.extend_from_slice(&v.to_be_bytes()),
        Tag::Long(v) => out.extend_from_slice(&v.to_be_bytes()),
        Tag::Float(v) => out.extend_from_slice(&v.to_bits().to_be_bytes()),
        Tag::Double(v) => out.extend_from_slice(&v.to_bits().to_be_bytes()),
        Tag::ByteArray(v) => {
            out.extend_from_slice(&(v.len() as i32).to_be_bytes());
            out.extend(v.iter().map(|&b| b as u8));
        }
        Tag::String(s) => put_string(out, s),
        Tag::List(elem, v) => {
            out.push(if v.is_empty() { *elem } else { v[0].id() });
            out.extend_from_slice(&(v.len() as i32).to_be_bytes());
            for x in v {
                put_payload(out, x);
            }
        }
        Tag::Compound(items) => {
            for (k, v) in items {
                out.push(v.id());
                put_string(out, k);
                put_payload(out, v);
            }
            out.push(0);
        }
        Tag::IntArray(v) => {
            out.extend_from_slice(&(v.len() as i32).to_be_bytes());
            for x in v {
                out.extend_from_slice(&x.to_be_bytes());
            }
        }
        Tag::LongArray(v) => {
            out.extend_from_slice(&(v.len() as i32).to_be_bytes());
            for x in v {
                out.extend_from_slice(&x.to_be_bytes());
            }
        }
    }
}

/// Java's modified UTF-8: UTF-16 units, each in 1-3 bytes, NUL as C0 80.
fn decode_mutf8(b: &[u8]) -> String {
    let mut units = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if c < 0x80 {
            units.push(c as u16);
            i += 1;
        } else if c & 0xE0 == 0xC0 && i + 1 < b.len() {
            units.push(((c as u16 & 0x1F) << 6) | (b[i + 1] as u16 & 0x3F));
            i += 2;
        } else if c & 0xF0 == 0xE0 && i + 2 < b.len() {
            units.push(((c as u16 & 0x0F) << 12) | ((b[i + 1] as u16 & 0x3F) << 6) | (b[i + 2] as u16 & 0x3F));
            i += 3;
        } else {
            units.push(0xFFFD);
            i += 1;
        }
    }
    String::from_utf16_lossy(&units)
}

fn encode_mutf8(s: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len());
    for u in s.encode_utf16() {
        match u {
            1..=0x7F => out.push(u as u8),
            0 | 0x80..=0x7FF => {
                out.push(0xC0 | (u >> 6) as u8);
                out.push(0x80 | (u & 0x3F) as u8);
            }
            _ => {
                out.push(0xE0 | (u >> 12) as u8);
                out.push(0x80 | ((u >> 6) & 0x3F) as u8);
                out.push(0x80 | (u & 0x3F) as u8);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_every_type() {
        let root = Tag::Compound(vec![
            ("b".into(), Tag::Byte(-3)),
            ("s".into(), Tag::Short(300)),
            ("i".into(), Tag::Int(-70000)),
            ("l".into(), Tag::Long(1 << 40)),
            ("f".into(), Tag::Float(1.5)),
            ("d".into(), Tag::Double(-2.25)),
            ("ba".into(), Tag::ByteArray(vec![1, -1])),
            ("str".into(), Tag::String("Ünïcode ✓ 🎮 and a \0 nul".into())),
            ("list".into(), Tag::List(10, vec![Tag::Compound(vec![("x".into(), Tag::Int(1))])])),
            ("empty".into(), Tag::List(0, vec![])),
            ("ia".into(), Tag::IntArray(vec![1, 2, 3])),
            ("la".into(), Tag::LongArray(vec![-1])),
        ]);
        for gz in [false, true] {
            let bytes = write("root", &root, gz).unwrap();
            assert_eq!(read(&bytes).unwrap(), ("root".to_string(), root.clone()));
        }
    }

    #[test]
    fn rejects_truncated_and_oversized_data() {
        let bytes = write("", &Tag::Compound(vec![("a".into(), Tag::IntArray(vec![1; 10]))]), false).unwrap();
        assert!(read(&bytes[..bytes.len() - 3]).is_err());
        // A list claiming a billion elements must not allocate a billion.
        let mut evil = vec![10, 0, 0, 9, 0, 1, b'x', 3];
        evil.extend_from_slice(&i32::MAX.to_be_bytes());
        assert!(read(&evil).is_err());
    }
}
