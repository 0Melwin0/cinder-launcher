//! Content providers: Modrinth and CurseForge, behind one model ([`model`]).
//!
//! - Modrinth needs no key but requires an identifying User-Agent.
//! - CurseForge needs an API key, which this project does not ship: the user
//!   supplies their own. Files whose authors disallow third-party downloads
//!   come back without a URL ([`VersionFile::url`] is `None`) and must be
//!   downloaded by the user from the CurseForge website.

pub mod curseforge;
mod error;
pub mod model;
pub mod modrinth;
pub mod murmur;
pub mod text;

pub use curseforge::{CurseForge, PackFileInfo};
pub use error::ProviderError;
pub use model::*;
pub use modrinth::{ModCard, Modrinth};

use serde::de::DeserializeOwned;
use std::time::Duration;

/// Identifies us to the services (Modrinth requires a unique User-Agent).
pub const USER_AGENT: &str = concat!("cinder-launcher/", env!("CARGO_PKG_VERSION"), " (Minecraft launcher)");

pub fn http_client() -> reqwest::Client {
    reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .timeout(Duration::from_secs(30))
        .connect_timeout(Duration::from_secs(10))
        .build()
        .expect("static client configuration is valid")
}

/// Both services behind one handle.
#[derive(Clone)]
pub struct Providers {
    pub modrinth: Modrinth,
    pub curseforge: CurseForge,
}

impl Providers {
    pub fn new(curseforge_key: Option<String>) -> Self {
        let http = http_client();
        Self { modrinth: Modrinth::new(http.clone()), curseforge: CurseForge::new(http, curseforge_key) }
    }

    pub async fn search(&self, provider: Provider, q: &SearchQuery) -> Result<SearchPage, ProviderError> {
        match provider {
            Provider::Modrinth => self.modrinth.search(q).await,
            Provider::CurseForge => self.curseforge.search(q).await,
        }
    }

    pub async fn categories(&self, provider: Provider, kind: ContentKind) -> Result<Vec<Category>, ProviderError> {
        match provider {
            Provider::Modrinth => self.modrinth.categories(kind).await,
            Provider::CurseForge => self.curseforge.categories(kind).await,
        }
    }

    pub async fn project(&self, provider: Provider, id: &str) -> Result<Project, ProviderError> {
        match provider {
            Provider::Modrinth => self.modrinth.project(id).await,
            Provider::CurseForge => self.curseforge.project(id).await,
        }
    }

    /// Versions newest first, filtered to what fits.
    pub async fn versions(&self, provider: Provider, project: &str, filter: &VersionFilter) -> Result<Vec<ProjectVersion>, ProviderError> {
        match provider {
            Provider::Modrinth => self.modrinth.versions(project, filter).await,
            Provider::CurseForge => self.curseforge.versions(project, filter).await,
        }
    }

    pub async fn version(&self, provider: Provider, project: &str, version: &str) -> Result<ProjectVersion, ProviderError> {
        match provider {
            Provider::Modrinth => self.modrinth.version(version).await,
            Provider::CurseForge => self.curseforge.version(project, version).await,
        }
    }
}

/// The newest version on the most stable channel available: releases first,
/// then betas, then alphas. `list` is newest first.
pub fn pick_version(list: &[ProjectVersion]) -> Option<&ProjectVersion> {
    [Channel::Release, Channel::Beta, Channel::Alpha]
        .iter()
        .find_map(|c| list.iter().find(|v| v.channel == *c))
}

pub(crate) async fn send_json<T: DeserializeOwned>(
    service: &'static str,
    what: &str,
    req: reqwest::RequestBuilder,
) -> Result<T, ProviderError> {
    let mut attempt = 0;
    loop {
        let r = req
            .try_clone()
            .expect("requests without streaming bodies can be cloned")
            .send()
            .await
            .map_err(|source| ProviderError::Network { service, source })?;
        let status = r.status().as_u16();
        if status == 429 {
            let wait = r
                .headers()
                .get("x-ratelimit-reset")
                .or_else(|| r.headers().get("retry-after"))
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.parse::<u64>().ok())
                .unwrap_or(5);
            // One short wait is fine; anything longer goes back to the user.
            if attempt == 0 && wait <= 10 {
                attempt += 1;
                tracing::warn!(service, wait, "rate limited, waiting");
                tokio::time::sleep(Duration::from_secs(wait.max(1))).await;
                continue;
            }
            return Err(ProviderError::RateLimited { service, retry_after_secs: wait });
        }
        if !(200..300).contains(&status) {
            return Err(match (service, status) {
                ("CurseForge", 401 | 403) => ProviderError::BadApiKey,
                _ => ProviderError::Status { service, status, what: what.to_string() },
            });
        }
        let bytes = r.bytes().await.map_err(|source| ProviderError::Network { service, source })?;
        return serde_json::from_slice(&bytes).map_err(|source| ProviderError::Decode { service, what: what.to_string(), source });
    }
}

/// Encode one URL path segment or query value.
pub(crate) fn enc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}
