//! The identity passed to the game.

use md5::{Digest, Md5};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UserType {
    /// Microsoft account.
    Msa,
    /// No authentication. The UI only offers this once an account that owns
    /// the game has been added (see docs/ARCHITECTURE.md, licensing).
    Offline,
}

#[derive(Clone)]
pub struct Session {
    pub name: String,
    /// UUID without dashes.
    pub uuid: String,
    pub access_token: String,
    pub xuid: Option<String>,
    pub user_type: UserType,
}

impl std::fmt::Debug for Session {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Session")
            .field("name", &self.name)
            .field("uuid", &self.uuid)
            .field("access_token", &"<redacted>")
            .field("user_type", &self.user_type)
            .finish()
    }
}

#[derive(Debug, thiserror::Error)]
#[error("invalid player name '{0}': use 3–16 characters A–Z, a–z, 0–9 or _")]
pub struct InvalidName(pub String);

impl Session {
    /// Offline session with the same UUID the vanilla server uses for offline
    /// players: an MD5 (v3) UUID of `OfflinePlayer:<name>`.
    pub fn offline(name: &str) -> Result<Self, InvalidName> {
        let valid = (3..=16).contains(&name.len())
            && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
        if !valid {
            return Err(InvalidName(name.to_string()));
        }
        let mut hash: [u8; 16] = Md5::digest(format!("OfflinePlayer:{name}").as_bytes()).into();
        hash[6] = (hash[6] & 0x0f) | 0x30; // version 3
        hash[8] = (hash[8] & 0x3f) | 0x80; // IETF variant
        Ok(Self {
            name: name.to_string(),
            uuid: hex::encode(hash),
            access_token: "0".into(),
            xuid: None,
            user_type: UserType::Offline,
        })
    }

    pub(crate) fn user_type_str(&self) -> &'static str {
        match self.user_type {
            UserType::Msa => "msa",
            UserType::Offline => "legacy",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offline_uuid_matches_vanilla() {
        // Java: UUID.nameUUIDFromBytes("OfflinePlayer:Notch".getBytes(UTF_8))
        assert_eq!(Session::offline("Notch").unwrap().uuid, "b50ad385829d3141a2167e7d7539ba7f");
        assert!(Session::offline("no spaces").is_err());
        assert!(Session::offline("ab").is_err());
    }
}
