use crate::hash::ExpectedHash;
use std::path::PathBuf;

/// One file to fetch.
#[derive(Clone, Debug)]
pub struct Job {
    /// Candidate URLs, tried in order (primary first, then mirrors).
    pub urls: Vec<String>,
    /// Final location. Data is written to `<dest>.part` and renamed on success.
    pub dest: PathBuf,
    pub hash: Option<ExpectedHash>,
    pub size: Option<u64>,
    /// Re-download even if `dest` exists. Used for unhashed metadata that can change
    /// (e.g. the Mojang version manifest).
    pub always_fetch: bool,
}

impl Job {
    pub fn new(url: impl Into<String>, dest: impl Into<PathBuf>) -> Self {
        Self {
            urls: vec![url.into()],
            dest: dest.into(),
            hash: None,
            size: None,
            always_fetch: false,
        }
    }

    pub fn sha1(mut self, hex: impl Into<String>) -> Self {
        self.hash = Some(ExpectedHash::sha1(hex));
        self
    }

    pub fn sha256(mut self, hex: impl Into<String>) -> Self {
        self.hash = Some(ExpectedHash::sha256(hex));
        self
    }

    pub fn size(mut self, size: u64) -> Self {
        self.size = Some(size);
        self
    }

    pub fn mirror(mut self, url: impl Into<String>) -> Self {
        self.urls.push(url.into());
        self
    }

    pub fn always_fetch(mut self) -> Self {
        self.always_fetch = true;
        self
    }
}
