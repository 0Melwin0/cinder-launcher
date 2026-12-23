//! Skins and capes of a signed-in Java profile, through Minecraft services.
//! Every call takes a fresh session from [`Accounts::session`], so a stale
//! token is refreshed first.

use crate::{AuthError, Accounts};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum SkinVariant {
    Classic,
    Slim,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Skin {
    pub id: String,
    /// "ACTIVE" or "INACTIVE".
    pub state: String,
    pub url: String,
    #[serde(deserialize_with = "variant")]
    pub variant: SkinVariant,
    #[serde(default)]
    pub alias: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Cape {
    pub id: String,
    pub state: String,
    pub url: String,
    #[serde(default)]
    pub alias: Option<String>,
}

/// What the profile wears and owns.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Wardrobe {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub skins: Vec<Skin>,
    #[serde(default)]
    pub capes: Vec<Cape>,
}

impl Wardrobe {
    pub fn active_skin(&self) -> Option<&Skin> {
        self.skins.iter().find(|s| s.state == "ACTIVE")
    }
    pub fn active_cape(&self) -> Option<&Cape> {
        self.capes.iter().find(|c| c.state == "ACTIVE")
    }
}

fn variant<'de, D: serde::Deserializer<'de>>(d: D) -> Result<SkinVariant, D::Error> {
    let s = String::deserialize(d)?;
    Ok(if s.eq_ignore_ascii_case("slim") { SkinVariant::Slim } else { SkinVariant::Classic })
}

/// Check a skin file before uploading: a PNG, 64×64 or legacy 64×32.
pub fn check_skin_png(bytes: &[u8]) -> Result<(), AuthError> {
    let bad = |m: &str| AuthError::BadResponse { step: "skin file", detail: m.to_string() };
    if bytes.len() < 24 || &bytes[..8] != b"\x89PNG\r\n\x1a\n" || &bytes[12..16] != b"IHDR" {
        return Err(bad("this is not a PNG image"));
    }
    if bytes.len() > 1024 * 1024 {
        return Err(bad("the image is too large for a skin"));
    }
    let w = u32::from_be_bytes(bytes[16..20].try_into().unwrap());
    let h = u32::from_be_bytes(bytes[20..24].try_into().unwrap());
    if !(w == 64 && (h == 64 || h == 32)) {
        return Err(bad(&format!("a skin must be 64×64 (or 64×32) pixels; this image is {w}×{h}")));
    }
    Ok(())
}

impl Accounts {
    async fn wardrobe_call(&self, step: &'static str, req: reqwest::RequestBuilder) -> Result<Wardrobe, AuthError> {
        let resp = req.send().await.map_err(|source| AuthError::Network { step, source })?;
        let status = resp.status();
        if status == reqwest::StatusCode::UNAUTHORIZED {
            return Err(AuthError::ReauthRequired);
        }
        if status == reqwest::StatusCode::NOT_FOUND {
            return Err(AuthError::NoProfile);
        }
        if status == reqwest::StatusCode::TOO_MANY_REQUESTS {
            return Err(AuthError::Http { step, status: 429, detail: "Minecraft services ask to wait a moment before changing this again".into() });
        }
        if !status.is_success() {
            let body = resp.text().await.unwrap_or_default();
            // Errors come as {"errorMessage": "..."} or {"error": "..."}.
            let detail = serde_json::from_str::<serde_json::Value>(&body)
                .ok()
                .and_then(|v| v["errorMessage"].as_str().or(v["error"].as_str()).map(str::to_string))
                .unwrap_or_else(|| body.lines().next().unwrap_or("").chars().take(200).collect());
            return Err(AuthError::Http { step, status: status.as_u16(), detail });
        }
        resp.json().await.map_err(|e| AuthError::BadResponse { step, detail: e.to_string() })
    }

    fn profile_url(&self, tail: &str) -> String {
        format!("{}{tail}", self.endpoints.mc_profile)
    }

    /// Skins and capes of an account.
    pub async fn wardrobe(&self, account: &str) -> Result<Wardrobe, AuthError> {
        let s = self.session(account).await?;
        self.wardrobe_call("skin lookup", self.http.get(self.profile_url("")).bearer_auth(&s.access_token)).await
    }

    /// Upload a skin image (PNG bytes).
    pub async fn upload_skin(&self, account: &str, png: Vec<u8>, variant: SkinVariant) -> Result<Wardrobe, AuthError> {
        check_skin_png(&png)?;
        let s = self.session(account).await?;
        let part = reqwest::multipart::Part::bytes(png).file_name("skin.png").mime_str("image/png").expect("valid mime");
        let v = match variant {
            SkinVariant::Classic => "classic",
            SkinVariant::Slim => "slim",
        };
        let form = reqwest::multipart::Form::new().text("variant", v).part("file", part);
        self.wardrobe_call("skin upload", self.http.post(self.profile_url("/skins")).bearer_auth(&s.access_token).multipart(form)).await
    }

    /// Wear a skin that is already online (e.g. one from the profile's history).
    pub async fn set_skin_url(&self, account: &str, url: &str, variant: SkinVariant) -> Result<Wardrobe, AuthError> {
        if !url.starts_with("https://") && !url.starts_with("http://textures.minecraft.net/") {
            return Err(AuthError::BadResponse { step: "skin change", detail: "the skin address must be a web address".into() });
        }
        let s = self.session(account).await?;
        let body = serde_json::json!({ "variant": variant, "url": url });
        self.wardrobe_call("skin change", self.http.post(self.profile_url("/skins")).bearer_auth(&s.access_token).json(&body)).await
    }

    /// Go back to the default skin.
    pub async fn reset_skin(&self, account: &str) -> Result<Wardrobe, AuthError> {
        let s = self.session(account).await?;
        self.wardrobe_call("skin reset", self.http.delete(self.profile_url("/skins/active")).bearer_auth(&s.access_token)).await
    }

    /// Wear one of the profile's capes, or none.
    pub async fn set_cape(&self, account: &str, cape_id: Option<&str>) -> Result<Wardrobe, AuthError> {
        let s = self.session(account).await?;
        let req = match cape_id {
            Some(id) => self.http.put(self.profile_url("/capes/active")).json(&serde_json::json!({ "capeId": id })),
            None => self.http.delete(self.profile_url("/capes/active")),
        };
        self.wardrobe_call("cape change", req.bearer_auth(&s.access_token)).await
    }
}
