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
mod skin_library;
mod skins;

pub use accounts::{Account, Accounts, AuthSession};
pub use error::{AuthError, XboxError};
pub use msa::{DeviceCode, Endpoints, MinecraftLogin, MsTokens, MsaClient, Profile, SCOPE};
pub use secrets::{KeyringStore, MemoryStore, SecretStore};
pub use skin_library::{SavedSkin, SkinLibrary};
pub use skins::{check_skin_png, Cape, Skin, SkinVariant, Wardrobe};

/// Cinder's own Azure app, approved by Mojang for Minecraft services. Not a
/// secret: desktop apps are public clients and have no client secret. Forks
/// should register their own (docs/AUTH_SETUP.md).
pub const DEFAULT_CLIENT_ID: &str = "a68f561b-100b-471a-86b4-ba3e6a1a2530";

/// The given client ID, or Cinder's own when it is blank.
pub fn client_id_or_default(id: &str) -> &str {
    match id.trim() {
        "" => DEFAULT_CLIENT_ID,
        id => id,
    }
}

/// Keyring service name used for all launcher secrets.
pub const KEYRING_SERVICE: &str = "launcher";
