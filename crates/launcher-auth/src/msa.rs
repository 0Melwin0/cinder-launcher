//! Microsoft OAuth (device code) → Xbox Live → XSTS → Minecraft services.

use crate::error::{AuthError, XboxError};
use serde::Deserialize;
use serde_json::json;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const SCOPE: &str = "XboxLive.signin offline_access";

#[derive(Clone, Debug)]
pub struct Endpoints {
    pub device_code: String,
    pub token: String,
    pub xbox_user: String,
    pub xsts: String,
    pub mc_login: String,
    pub mc_entitlements: String,
    pub mc_profile: String,
}

impl Default for Endpoints {
    fn default() -> Self {
        Self {
            device_code: "https://login.microsoftonline.com/consumers/oauth2/v2.0/devicecode".into(),
            token: "https://login.microsoftonline.com/consumers/oauth2/v2.0/token".into(),
            xbox_user: "https://user.auth.xboxlive.com/user/authenticate".into(),
            xsts: "https://xsts.auth.xboxlive.com/xsts/authorize".into(),
            mc_login: "https://api.minecraftservices.com/authentication/login_with_xbox".into(),
            mc_entitlements: "https://api.minecraftservices.com/entitlements/mcstore".into(),
            mc_profile: "https://api.minecraftservices.com/minecraft/profile".into(),
        }
    }
}

impl Endpoints {
    /// All endpoints under one base URL (for tests).
    pub fn with_base(base: &str) -> Self {
        Self {
            device_code: format!("{base}/devicecode"),
            token: format!("{base}/token"),
            xbox_user: format!("{base}/xbox/user"),
            xsts: format!("{base}/xsts"),
            mc_login: format!("{base}/mc/login"),
            mc_entitlements: format!("{base}/mc/entitlements"),
            mc_profile: format!("{base}/mc/profile"),
        }
    }
}

/// What the user must do to sign in.
#[derive(Clone, Debug, Deserialize)]
pub struct DeviceCode {
    pub(crate) device_code: String,
    pub user_code: String,
    pub verification_uri: String,
    pub expires_in: u64,
    #[serde(default = "default_interval")]
    pub interval: u64,
    pub message: String,
}

fn default_interval() -> u64 {
    5
}

#[derive(Clone, Deserialize)]
pub struct MsTokens {
    pub access_token: String,
    pub refresh_token: String,
    pub expires_in: u64,
}

impl std::fmt::Debug for MsTokens {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("MsTokens { <redacted> }")
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct Profile {
    /// UUID without dashes.
    pub id: String,
    pub name: String,
}

#[derive(Clone)]
pub struct MinecraftLogin {
    pub access_token: String,
    /// Unix seconds.
    pub expires_at: u64,
    pub profile: Profile,
    pub owns_game_entitlement: bool,
}

impl std::fmt::Debug for MinecraftLogin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MinecraftLogin")
            .field("access_token", &"<redacted>")
            .field("expires_at", &self.expires_at)
            .field("profile", &self.profile)
            .finish()
    }
}

#[derive(Deserialize)]
struct OAuthError {
    error: String,
    #[serde(default)]
    error_description: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct XboxResponse {
    token: String,
    display_claims: DisplayClaims,
}

#[derive(Deserialize)]
struct DisplayClaims {
    xui: Vec<Xui>,
}

#[derive(Deserialize)]
struct Xui {
    uhs: String,
}

#[derive(Deserialize)]
struct XstsError {
    #[serde(rename = "XErr")]
    xerr: u64,
    #[serde(rename = "Message", default)]
    message: String,
}

#[derive(Deserialize)]
struct McLoginResponse {
    access_token: String,
    expires_in: u64,
}

#[derive(Deserialize)]
struct Entitlements {
    #[serde(default)]
    items: Vec<EntitlementItem>,
}

#[derive(Deserialize)]
struct EntitlementItem {
    name: String,
}

#[derive(Clone)]
pub struct MsaClient {
    http: reqwest::Client,
    client_id: String,
    endpoints: Endpoints,
}

pub(crate) fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

impl MsaClient {
    pub fn new(http: reqwest::Client, client_id: impl Into<String>) -> Result<Self, AuthError> {
        Self::with_endpoints(http, client_id, Endpoints::default())
    }

    pub fn with_endpoints(http: reqwest::Client, client_id: impl Into<String>, endpoints: Endpoints) -> Result<Self, AuthError> {
        let client_id = client_id.into();
        if client_id.trim().is_empty() {
            return Err(AuthError::MissingClientId);
        }
        Ok(Self { http, client_id, endpoints })
    }

    pub fn client_id(&self) -> &str {
        &self.client_id
    }

    /// Step 1: ask Microsoft for a code the user enters at `verification_uri`.
    pub async fn start_device_code(&self) -> Result<DeviceCode, AuthError> {
        let resp = self
            .http
            .post(&self.endpoints.device_code)
            .form(&[("client_id", self.client_id.as_str()), ("scope", SCOPE)])
            .send()
            .await
            .map_err(|e| net("device code request", e))?;
        if !resp.status().is_success() {
            return Err(oauth_failure("device code request", resp).await);
        }
        resp.json().await.map_err(|e| bad("device code request", e))
    }

    /// Step 2: poll until the user finishes in the browser (or gives up).
    pub async fn poll_device_code(&self, code: &DeviceCode) -> Result<MsTokens, AuthError> {
        let mut interval = Duration::from_secs(code.interval);
        let deadline = tokio::time::Instant::now() + Duration::from_secs(code.expires_in);
        loop {
            if tokio::time::Instant::now() >= deadline {
                return Err(AuthError::CodeExpired);
            }
            tokio::time::sleep(interval).await;
            let resp = self
                .http
                .post(&self.endpoints.token)
                .form(&[
                    ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
                    ("client_id", self.client_id.as_str()),
                    ("device_code", code.device_code.as_str()),
                ])
                .send()
                .await
                .map_err(|e| net("sign-in polling", e))?;
            if resp.status().is_success() {
                return resp.json().await.map_err(|e| bad("sign-in polling", e));
            }
            let status = resp.status().as_u16();
            let err: OAuthError = resp.json().await.map_err(|e| bad("sign-in polling", e))?;
            match err.error.as_str() {
                "authorization_pending" => {}
                "slow_down" => interval += Duration::from_secs(5),
                "authorization_declined" => return Err(AuthError::Declined),
                "expired_token" => return Err(AuthError::CodeExpired),
                _ => {
                    return Err(AuthError::Http {
                        step: "sign-in polling",
                        status,
                        detail: format!("{}: {}", err.error, first_line(&err.error_description)),
                    })
                }
            }
        }
    }

    /// Exchange a refresh token for new Microsoft tokens.
    pub async fn refresh(&self, refresh_token: &str) -> Result<MsTokens, AuthError> {
        let resp = self
            .http
            .post(&self.endpoints.token)
            .form(&[
                ("grant_type", "refresh_token"),
                ("client_id", self.client_id.as_str()),
                ("refresh_token", refresh_token),
                ("scope", SCOPE),
            ])
            .send()
            .await
            .map_err(|e| net("token refresh", e))?;
        if resp.status().is_success() {
            return resp.json().await.map_err(|e| bad("token refresh", e));
        }
        let status = resp.status().as_u16();
        match resp.json::<OAuthError>().await {
            Ok(e) if e.error == "invalid_grant" => Err(AuthError::ReauthRequired),
            Ok(e) => Err(AuthError::OAuth(format!("{}: {}", e.error, first_line(&e.error_description)))),
            Err(_) => Err(AuthError::Http { step: "token refresh", status, detail: String::new() }),
        }
    }

    /// Steps 3–6: Microsoft access token → Minecraft access token + profile.
    pub async fn minecraft_login(&self, ms_access_token: &str) -> Result<MinecraftLogin, AuthError> {
        // Xbox Live user token.
        let resp = self
            .http
            .post(&self.endpoints.xbox_user)
            .header("Accept", "application/json")
            .json(&json!({
                "Properties": {
                    "AuthMethod": "RPS",
                    "SiteName": "user.auth.xboxlive.com",
                    "RpsTicket": format!("d={ms_access_token}"),
                },
                "RelyingParty": "http://auth.xboxlive.com",
                "TokenType": "JWT",
            }))
            .send()
            .await
            .map_err(|e| net("Xbox Live sign-in", e))?;
        let xbl: XboxResponse = expect_json("Xbox Live sign-in", resp).await?;

        // XSTS token for Minecraft services.
        let resp = self
            .http
            .post(&self.endpoints.xsts)
            .header("Accept", "application/json")
            .json(&json!({
                "Properties": { "SandboxId": "RETAIL", "UserTokens": [xbl.token] },
                "RelyingParty": "rp://api.minecraftservices.com/",
                "TokenType": "JWT",
            }))
            .send()
            .await
            .map_err(|e| net("XSTS authorization", e))?;
        if resp.status() == reqwest::StatusCode::UNAUTHORIZED {
            let body = resp.text().await.unwrap_or_default();
            return Err(match serde_json::from_str::<XstsError>(&body) {
                Ok(e) => AuthError::Xbox(XboxError::from_code(e.xerr, e.message)),
                Err(_) => AuthError::Http { step: "XSTS authorization", status: 401, detail: first_line(&body) },
            });
        }
        let xsts: XboxResponse = expect_json("XSTS authorization", resp).await?;
        let uhs = xsts
            .display_claims
            .xui
            .first()
            .map(|x| x.uhs.clone())
            .ok_or(AuthError::BadResponse { step: "XSTS authorization", detail: "no user hash".into() })?;

        // Minecraft services.
        let resp = self
            .http
            .post(&self.endpoints.mc_login)
            .json(&json!({ "identityToken": format!("XBL3.0 x={uhs};{}", xsts.token) }))
            .send()
            .await
            .map_err(|e| net("Minecraft sign-in", e))?;
        if resp.status() == reqwest::StatusCode::FORBIDDEN {
            return Err(AuthError::AppNotApproved);
        }
        let mc: McLoginResponse = expect_json("Minecraft sign-in", resp).await?;
        let issued = now();

        let owns_game_entitlement = match self
            .http
            .get(&self.endpoints.mc_entitlements)
            .bearer_auth(&mc.access_token)
            .send()
            .await
        {
            Ok(r) if r.status().is_success() => r
                .json::<Entitlements>()
                .await
                .map(|e| e.items.iter().any(|i| i.name == "game_minecraft" || i.name == "product_minecraft"))
                .unwrap_or(false),
            _ => false,
        };

        let profile = self.profile(&mc.access_token).await?;
        Ok(MinecraftLogin {
            access_token: mc.access_token,
            expires_at: issued + mc.expires_in,
            profile,
            owns_game_entitlement,
        })
    }

    /// The Java Edition profile. A 404 means no game ownership (or no name chosen yet).
    /// Game Pass users have a profile without a store entitlement, so the profile is
    /// the ownership check.
    pub async fn profile(&self, mc_access_token: &str) -> Result<Profile, AuthError> {
        let resp = self
            .http
            .get(&self.endpoints.mc_profile)
            .bearer_auth(mc_access_token)
            .send()
            .await
            .map_err(|e| net("profile lookup", e))?;
        if resp.status() == reqwest::StatusCode::NOT_FOUND {
            return Err(AuthError::NoProfile);
        }
        expect_json("profile lookup", resp).await
    }
}

fn net(step: &'static str, source: reqwest::Error) -> AuthError {
    AuthError::Network { step, source }
}

fn bad(step: &'static str, e: reqwest::Error) -> AuthError {
    AuthError::BadResponse { step, detail: e.to_string() }
}

fn first_line(s: &str) -> String {
    s.lines().next().unwrap_or("").chars().take(200).collect()
}

async fn oauth_failure(step: &'static str, resp: reqwest::Response) -> AuthError {
    let status = resp.status().as_u16();
    match resp.json::<OAuthError>().await {
        Ok(e) if e.error == "unauthorized_client" || e.error == "invalid_client" => AuthError::OAuth(format!(
            "{}: {} (check the Azure app: it must allow personal Microsoft accounts and public client flows)",
            e.error,
            first_line(&e.error_description)
        )),
        Ok(e) => AuthError::OAuth(format!("{}: {}", e.error, first_line(&e.error_description))),
        Err(_) => AuthError::Http { step, status, detail: String::new() },
    }
}

async fn expect_json<T: serde::de::DeserializeOwned>(step: &'static str, resp: reqwest::Response) -> Result<T, AuthError> {
    let status = resp.status();
    if !status.is_success() {
        let body = resp.text().await.unwrap_or_default();
        return Err(AuthError::Http { step, status: status.as_u16(), detail: first_line(&body) });
    }
    resp.json().await.map_err(|e| bad(step, e))
}
