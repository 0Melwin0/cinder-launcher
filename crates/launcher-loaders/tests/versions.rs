//! Version listing against a mock server: ordering, recommendations,
//! game-version filtering and "not available" handling.

use launcher_download::{Engine, EngineConfig};
use launcher_loaders::{Endpoints, LoaderKind, Loaders};
use launcher_mc::{Environment, Installer, Layout};
use serde_json::json;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

async fn setup() -> (MockServer, Loaders, tempfile::TempDir) {
    let server = MockServer::start().await;
    let dir = tempfile::tempdir().unwrap();
    let engine = Engine::new(EngineConfig { max_retries: 0, ..Default::default() }).unwrap();
    let installer = Installer::new(engine.clone(), Layout::new(dir.path()), Environment::current());
    let loaders = Loaders::with_endpoints(engine, installer, Endpoints::with_base(&server.uri()));
    (server, loaders, dir)
}

fn names(list: &[launcher_loaders::LoaderVersion]) -> Vec<&str> {
    list.iter().map(|v| v.version.as_str()).collect()
}

#[tokio::test]
async fn fabric_recommends_newest_stable() {
    let (server, loaders, _d) = setup().await;
    Mock::given(method("GET"))
        .and(path("/fabric/v2/versions/loader/1.21.4"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([
            {"loader": {"version": "0.17.0", "stable": false}},
            {"loader": {"version": "0.16.10", "stable": true}},
            {"loader": {"version": "0.16.9", "stable": true}}
        ])))
        .mount(&server)
        .await;
    let list = loaders.versions(LoaderKind::Fabric, "1.21.4").await.unwrap();
    assert_eq!(names(&list), ["0.17.0", "0.16.10", "0.16.9"]);
    assert!(list[1].recommended && !list[0].recommended && !list[0].stable);
}

#[tokio::test]
async fn unknown_game_version_is_empty() {
    let (server, loaders, _d) = setup().await;
    Mock::given(method("GET"))
        .and(path("/fabric/v2/versions/loader/9.9.9"))
        .respond_with(ResponseTemplate::new(400))
        .mount(&server)
        .await;
    assert!(loaders.versions(LoaderKind::Fabric, "9.9.9").await.unwrap().is_empty());
}

#[tokio::test]
async fn forge_promotions_and_old_suffixes() {
    let (server, loaders, _d) = setup().await;
    Mock::given(method("GET"))
        .and(path("/forge-files/net/minecraftforge/forge/maven-metadata.json"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "1.8.9": ["1.8.9-11.15.1.1722-1.8.9", "1.8.9-11.15.1.2318-1.8.9", "1.8.9-11.15.1.859-1.8.9"],
            "1.12.2": ["1.12.2-14.23.5.2859"]
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/forge-files/net/minecraftforge/forge/promotions_slim.json"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "promos": {"1.8.9-recommended": "11.15.1.1722", "1.8.9-latest": "11.15.1.2318"}
        })))
        .mount(&server)
        .await;
    let list = loaders.versions(LoaderKind::Forge, "1.8.9").await.unwrap();
    assert_eq!(names(&list), ["11.15.1.2318-1.8.9", "11.15.1.1722-1.8.9", "11.15.1.859-1.8.9"]);
    assert!(list[1].recommended);
    assert_eq!(list.iter().filter(|v| v.recommended).count(), 1);
    assert!(loaders.versions(LoaderKind::Forge, "1.7.10").await.unwrap().is_empty());
}

#[tokio::test]
async fn neoforge_filters_by_game_version() {
    let (server, loaders, _d) = setup().await;
    Mock::given(method("GET"))
        .and(path("/neoforge/api/maven/versions/releases/net/neoforged/neoforge"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "versions": ["21.4.10-beta", "21.4.9", "21.1.200", "26.4.1.0-beta", "26.4.1.3-beta", "26.4.0.30-beta"]
        })))
        .mount(&server)
        .await;
    let list = loaders.versions(LoaderKind::NeoForge, "26.4.1").await.unwrap();
    assert_eq!(names(&list), ["26.4.1.3-beta", "26.4.1.0-beta"]);
    assert!(list[0].recommended, "all betas: newest is recommended");
    let list = loaders.versions(LoaderKind::NeoForge, "1.21.4").await.unwrap();
    assert_eq!(names(&list), ["21.4.10-beta", "21.4.9"]);
    assert!(list[1].recommended, "newest stable wins over a newer beta");
    assert_eq!(names(&loaders.versions(LoaderKind::NeoForge, "26.4").await.unwrap()), ["26.4.0.30-beta"]);
}

#[tokio::test]
async fn offline_uses_cached_list() {
    let (server, loaders, _d) = setup().await;
    Mock::given(method("GET"))
        .and(path("/fabric/v2/versions/loader/1.21.4"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([{"loader": {"version": "0.16.9", "stable": true}}])))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    assert_eq!(loaders.versions(LoaderKind::Fabric, "1.21.4").await.unwrap().len(), 1);
    drop(server); // network gone
    assert_eq!(loaders.versions(LoaderKind::Fabric, "1.21.4").await.unwrap().len(), 1);
}
