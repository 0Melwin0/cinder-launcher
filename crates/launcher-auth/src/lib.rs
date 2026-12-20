//! Microsoft account sign-in for Minecraft: Microsoft identity platform
//! device-code flow → Xbox Live → XSTS → Minecraft services, plus account
//! storage with tokens kept in the OS keyring.
//!
//! A real sign-in needs an Azure app registration whose client ID Mojang has
//! approved for Minecraft services (see docs/AUTH_SETUP.md).

mod accounts;
mod error;
mod msa;
mod secrets;

pub use accounts::{Account, Accounts, AuthSession};
pub use error::{AuthError, XboxError};
pub use msa::{DeviceCode, Endpoints, MinecraftLogin, MsTokens, MsaClient, Profile, SCOPE};
pub use secrets::{KeyringStore, MemoryStore, SecretStore};

/// Keyring service name used for all launcher secrets.
pub const KEYRING_SERVICE: &str = "launcher";
