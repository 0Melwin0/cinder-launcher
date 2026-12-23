//! Stored accounts. `accounts.json` holds only non-secret metadata; tokens
//! live in a [`SecretStore`].

use crate::error::AuthError;
use crate::msa::{now, DeviceCode, MinecraftLogin, MsaClient};
use crate::secrets::SecretStore;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Refresh the Minecraft token when it has less than this left.
const REFRESH_MARGIN_SECS: u64 = 300;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Account {
    /// Minecraft profile UUID (no dashes).
    pub id: String,
    pub name: String,
    /// Azure app the refresh token belongs to.
    pub client_id: String,
    /// Unix seconds.
    pub mc_token_expires_at: u64,
    pub owns_game_entitlement: bool,
    pub added_at: u64,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct AccountsFile {
    #[serde(default)]
    default: Option<String>,
    #[serde(default)]
    accounts: Vec<Account>,
}

/// Credentials ready to hand to the game.
#[derive(Clone)]
pub struct AuthSession {
    pub id: String,
    pub name: String,
    pub access_token: String,
}

impl std::fmt::Debug for AuthSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AuthSession")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("access_token", &"<redacted>")
            .finish()
    }
}

pub struct Accounts {
    pub(crate) path: PathBuf,
    pub(crate) secrets: Arc<dyn SecretStore>,
    pub(crate) http: reqwest::Client,
    pub(crate) endpoints: crate::msa::Endpoints,
}

fn refresh_key(id: &str) -> String {
    format!("msa-refresh:{id}")
}
fn mc_key(id: &str) -> String {
    format!("mc-access:{id}")
}

impl Accounts {
    pub fn new(path: impl Into<PathBuf>, secrets: Arc<dyn SecretStore>, http: reqwest::Client) -> Self {
        Self { path: path.into(), secrets, http, endpoints: Default::default() }
    }

    pub fn with_endpoints(mut self, endpoints: crate::msa::Endpoints) -> Self {
        self.endpoints = endpoints;
        self
    }

    pub fn client(&self, client_id: &str) -> Result<MsaClient, AuthError> {
        MsaClient::with_endpoints(self.http.clone(), client_id, self.endpoints.clone())
    }

    fn load(&self) -> Result<AccountsFile, AuthError> {
        match std::fs::read(&self.path) {
            Ok(b) => serde_json::from_slice(&b).map_err(|e| AuthError::Io {
                path: self.path.display().to_string(),
                source: std::io::Error::new(std::io::ErrorKind::InvalidData, e),
            }),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(AccountsFile::default()),
            Err(e) => Err(io(&self.path, e)),
        }
    }

    fn save(&self, file: &AccountsFile) -> Result<(), AuthError> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| io(parent, e))?;
        }
        let tmp = self.path.with_extension("json.tmp");
        let data = serde_json::to_vec_pretty(file).expect("serializable");
        std::fs::write(&tmp, data).map_err(|e| io(&tmp, e))?;
        std::fs::rename(&tmp, &self.path).map_err(|e| io(&self.path, e))
    }

    pub fn list(&self) -> Result<Vec<Account>, AuthError> {
        Ok(self.load()?.accounts)
    }

    pub fn default_account(&self) -> Result<Option<Account>, AuthError> {
        let f = self.load()?;
        Ok(f.default
            .and_then(|d| f.accounts.iter().find(|a| a.id == d).cloned())
            .or_else(|| f.accounts.first().cloned()))
    }

    /// Find by UUID or (case-insensitive) name.
    pub fn find(&self, id_or_name: &str) -> Result<Account, AuthError> {
        self.load()?
            .accounts
            .into_iter()
            .find(|a| a.id == id_or_name || a.name.eq_ignore_ascii_case(id_or_name))
            .ok_or_else(|| AuthError::UnknownAccount(id_or_name.into()))
    }

    pub fn set_default(&self, id_or_name: &str) -> Result<(), AuthError> {
        let acc = self.find(id_or_name)?;
        let mut f = self.load()?;
        f.default = Some(acc.id);
        self.save(&f)
    }

    /// Offline play is only offered once an account that owns the game was added.
    /// Every stored account passed the profile check (no profile = not stored).
    pub fn offline_allowed(&self) -> Result<bool, AuthError> {
        Ok(!self.load()?.accounts.is_empty())
    }

    /// Full sign-in: show the code via `on_code`, wait for the browser step,
    /// then store the account. Signing in again with the same profile updates it.
    pub async fn add_with_device_code(
        &self,
        client_id: &str,
        on_code: impl FnOnce(&DeviceCode),
    ) -> Result<Account, AuthError> {
        let client = self.client(client_id)?;
        let code = client.start_device_code().await?;
        on_code(&code);
        let ms = client.poll_device_code(&code).await?;
        let mc = client.minecraft_login(&ms.access_token).await?;
        self.store(client_id, &ms.refresh_token, &mc)
    }

    fn store(&self, client_id: &str, refresh_token: &str, mc: &MinecraftLogin) -> Result<Account, AuthError> {
        let id = mc.profile.id.clone();
        self.secrets.set(&refresh_key(&id), refresh_token)?;
        self.secrets.set(&mc_key(&id), &mc.access_token)?;
        let mut f = self.load()?;
        let added_at = f.accounts.iter().find(|a| a.id == id).map(|a| a.added_at).unwrap_or_else(now);
        let account = Account {
            id: id.clone(),
            name: mc.profile.name.clone(),
            client_id: client_id.into(),
            mc_token_expires_at: mc.expires_at,
            owns_game_entitlement: mc.owns_game_entitlement,
            added_at,
        };
        f.accounts.retain(|a| a.id != id);
        f.accounts.push(account.clone());
        if f.default.is_none() {
            f.default = Some(id);
        }
        self.save(&f)?;
        Ok(account)
    }

    pub fn remove(&self, id_or_name: &str) -> Result<Account, AuthError> {
        let acc = self.find(id_or_name)?;
        self.secrets.delete(&refresh_key(&acc.id))?;
        self.secrets.delete(&mc_key(&acc.id))?;
        let mut f = self.load()?;
        f.accounts.retain(|a| a.id != acc.id);
        if f.default.as_deref() == Some(acc.id.as_str()) {
            f.default = f.accounts.first().map(|a| a.id.clone());
        }
        self.save(&f)?;
        Ok(acc)
    }

    /// A valid Minecraft token for launching, refreshing through Microsoft if needed.
    /// Also picks up a renamed profile.
    pub async fn session(&self, id_or_name: &str) -> Result<AuthSession, AuthError> {
        let acc = self.find(id_or_name)?;
        if acc.mc_token_expires_at > now() + REFRESH_MARGIN_SECS {
            if let Some(token) = self.secrets.get(&mc_key(&acc.id))? {
                return Ok(AuthSession { id: acc.id, name: acc.name, access_token: token });
            }
        }
        let refresh = self.secrets.get(&refresh_key(&acc.id))?.ok_or(AuthError::ReauthRequired)?;
        let client = self.client(&acc.client_id)?;
        let ms = client.refresh(&refresh).await?;
        let mc = client.minecraft_login(&ms.access_token).await?;
        if mc.profile.id != acc.id {
            return Err(AuthError::BadResponse {
                step: "token refresh",
                detail: "refreshed token belongs to a different profile".into(),
            });
        }
        let acc = self.store(&acc.client_id, &ms.refresh_token, &mc)?;
        Ok(AuthSession { id: acc.id, name: acc.name, access_token: mc.access_token })
    }
}

fn io(path: &Path, source: std::io::Error) -> AuthError {
    AuthError::Io { path: path.display().to_string(), source }
}
