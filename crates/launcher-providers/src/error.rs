#[derive(Debug, thiserror::Error)]
pub enum ProviderError {
    #[error("network error talking to {service}: {source}")]
    Network {
        service: &'static str,
        #[source]
        source: reqwest::Error,
    },
    #[error("{service} answered HTTP {status} for {what}")]
    Status { service: &'static str, status: u16, what: String },
    #[error("{service} sent a response we couldn't read ({what}): {source}")]
    Decode {
        service: &'static str,
        what: String,
        #[source]
        source: serde_json::Error,
    },
    #[error("{service} is rate limiting requests; try again in {retry_after_secs} s")]
    RateLimited { service: &'static str, retry_after_secs: u64 },
    #[error("CurseForge needs an API key: add yours in Settings (or set LAUNCHER_CURSEFORGE_API_KEY)")]
    MissingApiKey,
    #[error("CurseForge refused this key. A key only works after CurseForge has approved your application (they email you). If yours is approved, check that you copied all of it")]
    BadApiKey,
    #[error("{0}")]
    Invalid(String),
}

impl ProviderError {
    pub fn is_not_found(&self) -> bool {
        matches!(self, ProviderError::Status { status: 404, .. })
    }
}
