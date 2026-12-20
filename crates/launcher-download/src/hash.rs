//! Hash algorithms used to verify downloads.

use sha1::Digest;
use std::io::Read;
use std::path::Path;

/// An expected digest, stored as lowercase hex.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum ExpectedHash {
    Sha1(String),
    Sha256(String),
}

impl ExpectedHash {
    pub fn sha1(hex: impl Into<String>) -> Self {
        Self::Sha1(hex.into().to_ascii_lowercase())
    }

    pub fn sha256(hex: impl Into<String>) -> Self {
        Self::Sha256(hex.into().to_ascii_lowercase())
    }

    pub fn hex(&self) -> &str {
        match self {
            Self::Sha1(h) | Self::Sha256(h) => h,
        }
    }

    pub fn hasher(&self) -> Hasher {
        match self {
            Self::Sha1(_) => Hasher::Sha1(sha1::Sha1::new()),
            Self::Sha256(_) => Hasher::Sha256(sha2::Sha256::new()),
        }
    }
}

/// Incremental hasher matching an [`ExpectedHash`] algorithm.
pub enum Hasher {
    Sha1(sha1::Sha1),
    Sha256(sha2::Sha256),
}

impl Hasher {
    pub fn update(&mut self, data: &[u8]) {
        match self {
            Self::Sha1(h) => h.update(data),
            Self::Sha256(h) => h.update(data),
        }
    }

    pub fn finalize_hex(self) -> String {
        match self {
            Self::Sha1(h) => hex::encode(h.finalize()),
            Self::Sha256(h) => hex::encode(h.finalize()),
        }
    }
}

/// Feed an existing file into `hasher` (blocking; call from `spawn_blocking`).
pub(crate) fn hash_file_into(path: &Path, hasher: &mut Hasher) -> std::io::Result<u64> {
    let mut file = std::fs::File::open(path)?;
    let mut buf = vec![0u8; 256 * 1024];
    let mut total = 0u64;
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            return Ok(total);
        }
        hasher.update(&buf[..n]);
        total += n as u64;
    }
}

/// Hash a whole file on the blocking pool and return lowercase hex.
pub async fn hash_file(path: &Path, algo: &ExpectedHash) -> std::io::Result<String> {
    let path = path.to_path_buf();
    let mut hasher = algo.hasher();
    tokio::task::spawn_blocking(move || {
        hash_file_into(&path, &mut hasher)?;
        Ok(hasher.finalize_hex())
    })
    .await
    .map_err(std::io::Error::other)?
}
