//! Secret storage. Tokens never go into plain files: the default store is the
//! OS keyring (Windows Credential Manager, macOS Keychain, Secret Service).

use crate::error::AuthError;
use std::collections::HashMap;
use std::sync::Mutex;

pub trait SecretStore: Send + Sync {
    fn get(&self, key: &str) -> Result<Option<String>, AuthError>;
    fn set(&self, key: &str, value: &str) -> Result<(), AuthError>;
    fn delete(&self, key: &str) -> Result<(), AuthError>;
}

/// In-memory store for tests and for "don't remember me" sessions.
#[derive(Default)]
pub struct MemoryStore(Mutex<HashMap<String, String>>);

impl SecretStore for MemoryStore {
    fn get(&self, key: &str) -> Result<Option<String>, AuthError> {
        Ok(self.0.lock().unwrap().get(key).cloned())
    }
    fn set(&self, key: &str, value: &str) -> Result<(), AuthError> {
        self.0.lock().unwrap().insert(key.into(), value.into());
        Ok(())
    }
    fn delete(&self, key: &str) -> Result<(), AuthError> {
        self.0.lock().unwrap().remove(key);
        Ok(())
    }
}

/// OS keyring. Windows limits one credential to 2,560 bytes (1,280 UTF-16
/// characters), and Microsoft refresh tokens can approach that, so values are
/// split into chunks: `<key>` holds `chunks:N`, `<key>#0..N` hold the parts.
pub struct KeyringStore {
    service: String,
}

const CHUNK: usize = 1000;
const CHUNK_MARK: &str = "chunks:";

impl KeyringStore {
    pub fn new(service: impl Into<String>) -> Self {
        Self { service: service.into() }
    }

    fn entry(&self, user: &str) -> Result<keyring::Entry, AuthError> {
        keyring::Entry::new(&self.service, user).map_err(|e| AuthError::Secret(e.to_string()))
    }

    fn read(&self, user: &str) -> Result<Option<String>, AuthError> {
        match self.entry(user)?.get_password() {
            Ok(v) => Ok(Some(v)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(AuthError::Secret(e.to_string())),
        }
    }

    fn remove(&self, user: &str) -> Result<(), AuthError> {
        match self.entry(user)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(AuthError::Secret(e.to_string())),
        }
    }

    fn chunk_count(head: &str) -> Option<usize> {
        head.strip_prefix(CHUNK_MARK)?.parse().ok()
    }
}

impl SecretStore for KeyringStore {
    fn get(&self, key: &str) -> Result<Option<String>, AuthError> {
        let Some(head) = self.read(key)? else { return Ok(None) };
        let Some(n) = Self::chunk_count(&head) else { return Ok(Some(head)) };
        let mut out = String::new();
        for i in 0..n {
            match self.read(&format!("{key}#{i}"))? {
                Some(part) => out.push_str(&part),
                None => return Err(AuthError::Secret(format!("secret '{key}' is incomplete (chunk {i} missing)"))),
            }
        }
        Ok(Some(out))
    }

    fn set(&self, key: &str, value: &str) -> Result<(), AuthError> {
        self.delete(key)?;
        if value.len() <= CHUNK && !value.starts_with(CHUNK_MARK) {
            return self.entry(key)?.set_password(value).map_err(|e| AuthError::Secret(e.to_string()));
        }
        let chars: Vec<char> = value.chars().collect();
        let parts: Vec<String> = chars.chunks(CHUNK).map(|c| c.iter().collect()).collect();
        for (i, part) in parts.iter().enumerate() {
            self.entry(&format!("{key}#{i}"))?
                .set_password(part)
                .map_err(|e| AuthError::Secret(e.to_string()))?;
        }
        // Head last, so a crash mid-write never points at missing chunks.
        self.entry(key)?
            .set_password(&format!("{CHUNK_MARK}{}", parts.len()))
            .map_err(|e| AuthError::Secret(e.to_string()))
    }

    fn delete(&self, key: &str) -> Result<(), AuthError> {
        if let Some(n) = self.read(key)?.as_deref().and_then(Self::chunk_count) {
            for i in 0..n {
                self.remove(&format!("{key}#{i}"))?;
            }
        }
        self.remove(key)
    }
}
