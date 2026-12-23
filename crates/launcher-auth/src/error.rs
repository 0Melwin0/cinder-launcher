#[derive(Debug, thiserror::Error)]
pub enum AuthError {
    #[error("no Azure application (client) ID configured; set LAUNCHER_MSA_CLIENT_ID or pass --client-id")]
    MissingClientId,
    #[error("network error during {step}: {source}")]
    Network {
        step: &'static str,
        #[source]
        source: reqwest::Error,
    },
    #[error("{step} failed with HTTP {status}: {detail}")]
    Http {
        step: &'static str,
        status: u16,
        detail: String,
    },
    #[error("sign-in was declined in the browser")]
    Declined,
    #[error("the sign-in code expired before it was used; start again")]
    CodeExpired,
    #[error("Microsoft rejected the request: {0}")]
    OAuth(String),
    #[error("Microsoft sign-in session expired or was revoked; sign in again")]
    ReauthRequired,
    #[error("{0}")]
    Xbox(XboxError),
    #[error(
        "Minecraft services refused this launcher's Azure app (HTTP 403). New Azure apps must be \
         approved by Mojang before they can sign in to Minecraft: https://aka.ms/mce-reviewappid"
    )]
    AppNotApproved,
    #[error("this Microsoft account does not own Minecraft: Java Edition, or has not created a profile name yet")]
    NoProfile,
    #[error("secure storage error: {0}")]
    Secret(String),
    #[error("account '{0}' not found")]
    UnknownAccount(String),
    #[error("I/O error at {path}: {source}")]
    Io {
        path: String,
        #[source]
        source: std::io::Error,
    },
    /// A skin picture or the saved skins couldn't be used.
    #[error("{0}")]
    Skin(String),
    #[error("unexpected response during {step}: {detail}")]
    BadResponse { step: &'static str, detail: String },
}

/// XSTS `XErr` codes that need a user-facing explanation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum XboxError {
    NoXboxAccount,
    CountryUnavailable,
    AdultVerificationRequired,
    ChildAccount,
    Other { code: u64, message: String },
}

impl XboxError {
    pub fn from_code(code: u64, message: String) -> Self {
        match code {
            2148916233 => Self::NoXboxAccount,
            2148916235 => Self::CountryUnavailable,
            2148916236 | 2148916237 => Self::AdultVerificationRequired,
            2148916238 => Self::ChildAccount,
            _ => Self::Other { code, message },
        }
    }
}

impl std::fmt::Display for XboxError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoXboxAccount => write!(f, "this Microsoft account has no Xbox profile yet; sign in once at https://www.xbox.com to create one"),
            Self::CountryUnavailable => write!(f, "Xbox Live is not available in this account's country or region"),
            Self::AdultVerificationRequired => write!(f, "this account needs adult verification on the Xbox website (required in South Korea)"),
            Self::ChildAccount => write!(f, "this is a child account; an adult must add it to a Microsoft family group first"),
            Self::Other { code, message } => write!(f, "Xbox sign-in failed (XErr {code}): {message}"),
        }
    }
}
