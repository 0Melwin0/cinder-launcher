//! Content-addressed store: each file is kept once, at `root/sha1/ab/abcdef…`,
//! and hard-linked (or copied, across volumes) into instances.

use crate::job::Job;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct CasStore {
    root: PathBuf,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Placement {
    HardLink,
    Copy,
    AlreadyPresent,
}

impl CasStore {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Path of the object with this SHA-1. Panics on input that is not 40 hex chars,
    /// since that would escape the store layout.
    pub fn path_for(&self, sha1: &str) -> PathBuf {
        assert!(
            sha1.len() == 40 && sha1.bytes().all(|b| b.is_ascii_hexdigit()),
            "invalid sha1: {sha1:?}"
        );
        let sha1 = sha1.to_ascii_lowercase();
        self.root.join("sha1").join(&sha1[..2]).join(&sha1)
    }

    /// A download job that fills the store slot for `sha1`.
    pub fn job(&self, url: impl Into<String>, sha1: &str, size: Option<u64>) -> Job {
        let mut job = Job::new(url, self.path_for(sha1)).sha1(sha1);
        job.size = size;
        job
    }

    /// Place the stored object at `target`: hard link if possible, else copy.
    /// An existing file at `target` that is already the same inode/content is left as is.
    pub async fn place(&self, sha1: &str, target: &Path) -> std::io::Result<Placement> {
        let src = self.path_for(sha1);
        if let Some(parent) = target.parent() {
            tokio::fs::create_dir_all(parent).await?;
        }
        if let (Ok(a), Ok(b)) = (tokio::fs::metadata(&src).await, tokio::fs::metadata(target).await) {
            if a.len() == b.len()
                && crate::hash::hash_file(target, &crate::ExpectedHash::sha1(sha1)).await? == sha1.to_ascii_lowercase()
            {
                return Ok(Placement::AlreadyPresent);
            }
            tokio::fs::remove_file(target).await?;
        }
        match tokio::fs::hard_link(&src, target).await {
            Ok(()) => Ok(Placement::HardLink),
            Err(_) => {
                tokio::fs::copy(&src, target).await?;
                Ok(Placement::Copy)
            }
        }
    }
}
