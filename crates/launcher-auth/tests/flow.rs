//! The whole sign-in chain against a mock server.

use launcher_auth::*;
use serde_json::json;
use std::sync::Arc;
use wiremock::matchers::{body_string_contains, header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const UUID: &str = "069a79f444e94726a5befca90e38aaf5";

async fn mount_chain(server: &MockServer, mc_token: &str) {
    Mock::given(method("POST"))
        .and(path("/xbox/user"))
        .and(body_string_contains("d=ms-access"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "Token": "xbl-token", "DisplayClaims": { "xui": [{ "uhs": "userhash" }] }
        })))
        .mount(server)
        .await;
    Mock::given(path("/xsts"))
        .and(body_string_contains("xbl-token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "Token": "xsts-token", "DisplayClaims": { "xui": [{ "uhs": "userhash" }] }
        })))
        .mount(server)
        .await;
    Mock::given(path("/mc/login"))
        .and(body_string_contains("XBL3.0 x=userhash;xsts-token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "access_token": mc_token, "expires_in": 86400, "token_type": "Bearer", "username": "x"
        })))
        .mount(server)
        .await;
    Mock::given(path("/mc/entitlements"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "items": [{ "name": "product_minecraft" }, { "name": "game_minecraft" }]
        })))
        .mount(server)
        .await;
    Mock::given(path("/mc/profile"))
        .and(header("authorization", format!("Bearer {mc_token}").as_str()))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "id": UUID, "name": "Steve" })))
        .mount(server)
        .await;
}

async fn mount_device_code(server: &MockServer) {
    Mock::given(path("/devicecode"))
        .and(body_string_contains("client_id=test-client"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "device_code": "dev-code", "user_code": "ABCD-EFGH",
            "verification_uri": "https://www.microsoft.com/link", "expires_in": 30, "interval": 0,
            "message": "Go to https://www.microsoft.com/link and enter ABCD-EFGH"
        })))
        .mount(server)
        .await;
}

fn accounts(server: &MockServer, dir: &tempfile::TempDir, secrets: Arc<MemoryStore>) -> Accounts {
    Accounts::new(dir.path().join("accounts.json"), secrets, reqwest::Client::new())
        .with_endpoints(Endpoints::with_base(&server.uri()))
}

#[tokio::test]
async fn device_code_sign_in_stores_account_without_secrets_on_disk() {
    let server = MockServer::start().await;
    mount_device_code(&server).await;
    // First poll: pending; second: tokens.
    Mock::given(path("/token"))
        .and(body_string_contains("device_code=dev-code"))
        .respond_with(ResponseTemplate::new(400).set_body_json(json!({ "error": "authorization_pending" })))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(path("/token"))
        .and(body_string_contains("device_code=dev-code"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "access_token": "ms-access", "refresh_token": "ms-refresh-1", "expires_in": 3600
        })))
        .mount(&server)
        .await;
    mount_chain(&server, "mc-token-1").await;

    let dir = tempfile::tempdir().unwrap();
    let secrets = Arc::new(MemoryStore::default());
    let accs = accounts(&server, &dir, secrets.clone());
    assert!(!accs.offline_allowed().unwrap());

    let mut shown = None;
    let acc = accs
        .add_with_device_code("test-client", |c| shown = Some(c.user_code.clone()))
        .await
        .unwrap();
    assert_eq!(shown.as_deref(), Some("ABCD-EFGH"));
    assert_eq!(acc.name, "Steve");
    assert_eq!(acc.id, UUID);
    assert!(acc.owns_game_entitlement);
    assert!(accs.offline_allowed().unwrap());
    assert_eq!(accs.default_account().unwrap().unwrap().id, UUID);

    let on_disk = std::fs::read_to_string(dir.path().join("accounts.json")).unwrap();
    assert!(!on_disk.contains("ms-refresh-1") && !on_disk.contains("mc-token-1"), "{on_disk}");
    assert_eq!(secrets.get(&format!("msa-refresh:{UUID}")).unwrap().as_deref(), Some("ms-refresh-1"));

    // Token still fresh: no network needed.
    let s = accs.session("steve").await.unwrap();
    assert_eq!(s.access_token, "mc-token-1");
}

#[tokio::test]
async fn expired_token_is_refreshed_and_refresh_token_rotated() {
    let server = MockServer::start().await;
    Mock::given(path("/token"))
        .and(body_string_contains("grant_type=refresh_token"))
        .and(body_string_contains("refresh_token=old-refresh"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "access_token": "ms-access", "refresh_token": "new-refresh", "expires_in": 3600
        })))
        .expect(1)
        .mount(&server)
        .await;
    mount_chain(&server, "mc-token-2").await;

    let dir = tempfile::tempdir().unwrap();
    let secrets = Arc::new(MemoryStore::default());
    std::fs::write(
        dir.path().join("accounts.json"),
        json!({ "accounts": [{
            "id": UUID, "name": "Steve", "client_id": "test-client",
            "mc_token_expires_at": 1, "owns_game_entitlement": true, "added_at": 1
        }]})
        .to_string(),
    )
    .unwrap();
    secrets.set(&format!("msa-refresh:{UUID}"), "old-refresh").unwrap();
    secrets.set(&format!("mc-access:{UUID}"), "stale").unwrap();

    let accs = accounts(&server, &dir, secrets.clone());
    let s = accs.session(UUID).await.unwrap();
    assert_eq!(s.access_token, "mc-token-2");
    assert_eq!(secrets.get(&format!("msa-refresh:{UUID}")).unwrap().as_deref(), Some("new-refresh"));
    let acc = accs.find(UUID).unwrap();
    assert!(acc.mc_token_expires_at > 1000);
    assert_eq!(acc.added_at, 1);
}

#[tokio::test]
async fn revoked_refresh_token_requires_reauth() {
    let server = MockServer::start().await;
    Mock::given(path("/token"))
        .respond_with(ResponseTemplate::new(400).set_body_json(json!({
            "error": "invalid_grant", "error_description": "AADSTS70000: expired"
        })))
        .mount(&server)
        .await;
    let client = MsaClient::with_endpoints(reqwest::Client::new(), "c", Endpoints::with_base(&server.uri())).unwrap();
    assert!(matches!(client.refresh("x").await, Err(AuthError::ReauthRequired)));
}

#[tokio::test]
async fn declined_sign_in() {
    let server = MockServer::start().await;
    mount_device_code(&server).await;
    Mock::given(path("/token"))
        .respond_with(ResponseTemplate::new(400).set_body_json(json!({ "error": "authorization_declined" })))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let accs = accounts(&server, &dir, Arc::new(MemoryStore::default()));
    let err = accs.add_with_device_code("test-client", |_| {}).await.unwrap_err();
    assert!(matches!(err, AuthError::Declined), "{err}");
}

#[tokio::test]
async fn xsts_child_account_error_is_explained() {
    let server = MockServer::start().await;
    Mock::given(path("/xbox/user"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "Token": "xbl-token", "DisplayClaims": { "xui": [{ "uhs": "h" }] }
        })))
        .mount(&server)
        .await;
    Mock::given(path("/xsts"))
        .respond_with(ResponseTemplate::new(401).set_body_json(json!({
            "Identity": "0", "XErr": 2148916238u64, "Message": "", "Redirect": "https://start.ui.xboxlive.com/AddChildToFamily"
        })))
        .mount(&server)
        .await;
    let client = MsaClient::with_endpoints(reqwest::Client::new(), "c", Endpoints::with_base(&server.uri())).unwrap();
    let err = client.minecraft_login("ms-access").await.unwrap_err();
    assert!(matches!(err, AuthError::Xbox(XboxError::ChildAccount)), "{err}");
    assert!(err.to_string().contains("family"));
}

#[tokio::test]
async fn unapproved_app_and_missing_profile() {
    let server = MockServer::start().await;
    Mock::given(path("/xbox/user"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "Token": "t", "DisplayClaims": { "xui": [{ "uhs": "h" }] }
        })))
        .mount(&server)
        .await;
    Mock::given(path("/xsts"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "Token": "t", "DisplayClaims": { "xui": [{ "uhs": "h" }] }
        })))
        .mount(&server)
        .await;
    Mock::given(path("/mc/login"))
        .respond_with(ResponseTemplate::new(403).set_body_string("Invalid app registration"))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    let client = MsaClient::with_endpoints(reqwest::Client::new(), "c", Endpoints::with_base(&server.uri())).unwrap();
    assert!(matches!(client.minecraft_login("a").await, Err(AuthError::AppNotApproved)));

    Mock::given(path("/mc/login"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "access_token": "m", "expires_in": 10 })))
        .mount(&server)
        .await;
    Mock::given(path("/mc/profile"))
        .respond_with(ResponseTemplate::new(404).set_body_json(json!({ "error": "NOT_FOUND" })))
        .mount(&server)
        .await;
    assert!(matches!(client.minecraft_login("a").await, Err(AuthError::NoProfile)));
}

#[test]
fn empty_client_id_is_rejected() {
    assert!(matches!(MsaClient::new(reqwest::Client::new(), " "), Err(AuthError::MissingClientId)));
}

/// Writes to the real OS keyring; run with `cargo test -p launcher-auth -- --ignored`.
#[test]
#[ignore]
fn keyring_round_trip_with_chunking() {
    let store = KeyringStore::new("launcher-selftest");
    let long: String = (0..3000).map(|i| char::from(b'a' + (i % 26) as u8)).collect();
    store.set("selftest", &long).unwrap();
    assert_eq!(store.get("selftest").unwrap().as_deref(), Some(long.as_str()));
    store.set("selftest", "short").unwrap();
    assert_eq!(store.get("selftest").unwrap().as_deref(), Some("short"));
    store.delete("selftest").unwrap();
    assert_eq!(store.get("selftest").unwrap(), None);
    assert_eq!(store.get("selftest#0").unwrap(), None);
}
