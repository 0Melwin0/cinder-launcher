//! Provider parsing and install planning against mock Modrinth/CurseForge
//! servers (no network, no API key needed).

use launcher_mods::{plan_install, Conflict, ContentManager, Target};
use launcher_providers::{curseforge::CurseForge, modrinth::Modrinth, ContentKind, Provider, Providers, SearchQuery, VersionFilter};
use serde_json::json;
use wiremock::matchers::{header, method, path, path_regex, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn mr_version(id: &str, project: &str, number: &str, kind: &str, deps: serde_json::Value, date: &str) -> serde_json::Value {
    json!({
        "id": id, "project_id": project, "name": number, "version_number": number, "version_type": kind,
        "game_versions": ["26.4.1"], "loaders": ["fabric"], "date_published": date,
        "files": [{ "url": format!("https://cdn.example/{project}-{number}.jar"), "filename": format!("{project}-{number}.jar"),
                    "size": 10, "primary": true, "hashes": { "sha1": "AA" } }],
        "dependencies": deps
    })
}

async fn modrinth(server: &MockServer) -> Providers {
    let http = launcher_providers::http_client();
    Providers { modrinth: Modrinth::with_base(http.clone(), &server.uri()), curseforge: CurseForge::with_base(http, &server.uri(), None) }
}

async fn mount_project(server: &MockServer, id: &str, title: &str, versions: serde_json::Value) {
    Mock::given(method("GET"))
        .and(path(format!("/project/{id}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": id, "slug": id, "title": title, "description": "", "body": "", "project_type": "mod"
        })))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("/project/{id}/members")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("/project/{id}/version")))
        .respond_with(ResponseTemplate::new(200).set_body_json(versions))
        .mount(server)
        .await;
}

#[tokio::test]
async fn modrinth_search_maps_hits_and_facets() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/search"))
        .and(query_param("facets", r#"[["project_type:mod"],["versions:26.4.1"],["categories:quilt","categories:fabric"]]"#))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "hits": [{ "project_id": "AANobbMI", "slug": "sodium", "title": "Sodium", "description": "fast",
                       "author": "jellysquid3", "icon_url": "", "downloads": 5, "date_modified": "2026-01-01",
                       "categories": ["optimization"] }],
            "offset": 0, "total_hits": 1
        })))
        .expect(1)
        .mount(&server)
        .await;
    let p = modrinth(&server).await;
    let q = SearchQuery { text: "sodium".into(), game_version: Some("26.4.1".into()), loader: Some("quilt".into()), limit: 10, ..Default::default() };
    let page = p.search(Provider::Modrinth, &q).await.unwrap();
    assert_eq!(page.total, 1);
    assert_eq!(page.hits[0].title, "Sodium");
    assert_eq!(page.hits[0].icon_url, None, "empty icon URL is treated as none");
}

#[tokio::test]
async fn packs_filter_by_version_and_exact_loader() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/search"))
        .and(query_param("facets", r#"[["project_type:modpack"],["versions:1.20.1"],["categories:quilt"]]"#))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "hits": [], "offset": 0, "total_hits": 0 })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/mods/search"))
        .and(query_param("classId", "4471"))
        .and(query_param("gameVersion", "1.20.1"))
        .and(query_param("modLoaderType", "5"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": [], "pagination": { "index": 0, "pageSize": 5, "resultCount": 0, "totalCount": 0 }
        })))
        .expect(1)
        .mount(&server)
        .await;
    let q = SearchQuery { kind: ContentKind::Modpack, game_version: Some("1.20.1".into()), loader: Some("quilt".into()), limit: 5, ..Default::default() };
    modrinth(&server).await.search(Provider::Modrinth, &q).await.unwrap();
    CurseForge::with_base(launcher_providers::http_client(), &server.uri(), Some("test-key".into())).search(&q).await.unwrap();
    // Modrinth sends a pack's versions for every loader.
    let version = |id: &str, loader: &str| {
        let mut v = mr_version(id, "pack", id, "release", json!([]), "2026-01-01");
        v["loaders"] = json!([loader]);
        v
    };
    Mock::given(method("GET"))
        .and(path("/project/pack/version"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([version("a", "fabric"), version("b", "quilt")])))
        .mount(&server)
        .await;
    let only = VersionFilter { game_version: None, loaders: vec!["quilt".into()] };
    let found = modrinth(&server).await.versions(Provider::Modrinth, "pack", &only).await.unwrap();
    assert_eq!(found.iter().map(|v| v.id.as_str()).collect::<Vec<_>>(), ["b"]);
    // Resource packs have no loader.
    assert!(ContentKind::ResourcePack.loader_filter("fabric").is_empty());
}

#[tokio::test]
async fn plan_resolves_required_dependencies_and_prefers_releases() {
    let server = MockServer::start().await;
    mount_project(
        &server,
        "iris",
        "Iris",
        json!([
            mr_version("i2", "iris", "2.0-beta", "beta", json!([]), "2026-03-01"),
            mr_version("i1", "iris", "1.0", "release", json!([
                { "project_id": "sodium", "version_id": null, "dependency_type": "required" },
                { "project_id": "extras", "version_id": null, "dependency_type": "optional" },
                { "project_id": "optifine", "version_id": null, "dependency_type": "incompatible" }
            ]), "2026-02-01"),
        ]),
    )
    .await;
    mount_project(&server, "sodium", "Sodium", json!([mr_version("s1", "sodium", "0.9", "release", json!([]), "2026-01-01")])).await;

    let dir = tempfile::tempdir().unwrap();
    let cm = ContentManager::new(dir.path().join("minecraft"), dir.path().join("content.json"));
    let target = Target { game_version: "26.4.1".into(), loader: Some("fabric".into()) };
    let p = modrinth(&server).await;
    let plan = plan_install(&p, &[], &target, Provider::Modrinth, ContentKind::Mod, "iris", None).await.unwrap();
    let names: Vec<_> = plan.files.iter().map(|f| (f.title.as_str(), f.version.version_number.as_str(), f.required_by.as_deref())).collect();
    assert_eq!(names, [("Iris", "1.0", None), ("Sodium", "0.9", Some("Iris"))]);
    assert!(plan.conflicts.is_empty());
    let _ = cm; // folder untouched by planning
    assert!(!dir.path().join("minecraft").exists());
}

#[tokio::test]
async fn vanilla_instance_refuses_mods() {
    let server = MockServer::start().await;
    let p = modrinth(&server).await;
    let target = Target { game_version: "26.4.1".into(), loader: None };
    let err = plan_install(&p, &[], &target, Provider::Modrinth, ContentKind::Mod, "x", None).await.unwrap_err();
    assert!(err.to_string().contains("mod loader"));
}

#[tokio::test]
async fn curseforge_needs_a_key_and_sends_it() {
    let server = MockServer::start().await;
    let http = launcher_providers::http_client();
    let cf = CurseForge::with_base(http, &server.uri(), None);
    let q = SearchQuery { text: "jei".into(), limit: 5, ..Default::default() };
    assert!(matches!(cf.search(&q).await, Err(launcher_providers::ProviderError::MissingApiKey)));

    Mock::given(method("GET"))
        .and(path("/mods/search"))
        .and(header("x-api-key", "test-key"))
        .and(query_param("classId", "6"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": [{ "id": 238222, "name": "JEI", "slug": "jei", "summary": "items", "downloadCount": 3.0e8,
                       "dateModified": "2026-01-01", "authors": [{ "name": "mezz" }], "categories": [{ "name": "API" }],
                       "logo": { "thumbnailUrl": "https://media.example/jei.png" }, "classId": 6, "links": {} }],
            "pagination": { "index": 0, "pageSize": 5, "resultCount": 1, "totalCount": 1 }
        })))
        .mount(&server)
        .await;
    cf.set_key(Some("test-key".into()));
    let page = cf.search(&q).await.unwrap();
    assert_eq!((page.hits[0].id.as_str(), page.hits[0].author.as_str(), page.hits[0].downloads), ("238222", "mezz", 300_000_000));

    Mock::given(method("GET"))
        .and(path("/mods/999"))
        .respond_with(ResponseTemplate::new(403))
        .mount(&server)
        .await;
    assert!(matches!(cf.project("999").await, Err(launcher_providers::ProviderError::BadApiKey)));
}

#[tokio::test]
async fn curseforge_restricted_file_becomes_manual_download() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/mods/100"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "data": {
            "id": 100, "name": "Restricted", "slug": "restricted", "classId": 6,
            "links": { "websiteUrl": "https://www.curseforge.com/minecraft/mc-mods/restricted" }
        }})))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/mods/100/description"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "data": "<p>Hi</p>" })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/mods/100/files"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": [
                { "id": 7, "modId": 100, "displayName": "Restricted 1.0", "fileName": "restricted-1.0.jar", "releaseType": 1,
                  "fileDate": "2026-01-02", "fileLength": 5, "downloadUrl": null, "gameVersions": ["26.4.1", "NeoForge"],
                  "hashes": [{ "value": "ABC", "algo": 1 }], "dependencies": [] },
                { "id": 6, "modId": 100, "displayName": "Restricted fabric", "fileName": "r-fabric.jar", "releaseType": 1,
                  "fileDate": "2026-01-03", "fileLength": 5, "downloadUrl": "https://x/r.jar", "gameVersions": ["26.4.1", "Fabric"],
                  "hashes": [], "dependencies": [] }
            ],
            "pagination": { "index": 0, "pageSize": 50, "resultCount": 2, "totalCount": 2 }
        })))
        .mount(&server)
        .await;
    let http = launcher_providers::http_client();
    let p = Providers {
        modrinth: Modrinth::with_base(http.clone(), &server.uri()),
        curseforge: CurseForge::with_base(http, &server.uri(), Some("k".into())),
    };
    // Loader filtering is ours: the Fabric file is newer but doesn't count.
    let versions = p.curseforge.versions("100", &VersionFilter { game_version: Some("26.4.1".into()), loaders: vec!["neoforge".into()] }).await.unwrap();
    assert_eq!(versions.len(), 1);
    assert_eq!(versions[0].loaders, ["neoforge"]);

    let target = Target { game_version: "26.4.1".into(), loader: Some("neoforge".into()) };
    let plan = plan_install(&p, &[], &target, Provider::CurseForge, ContentKind::Mod, "100", None).await.unwrap();
    assert!(plan.files.is_empty(), "nothing downloadable");
    match &plan.conflicts[..] {
        [Conflict::ManualDownload { filename, page_url, sha1, .. }] => {
            assert_eq!(filename, "restricted-1.0.jar");
            assert_eq!(page_url, "https://www.curseforge.com/minecraft/mc-mods/restricted/download/7");
            assert_eq!(sha1.as_deref(), Some("abc"));
        }
        other => panic!("unexpected conflicts {other:?}"),
    }
}

#[test]
fn content_manager_toggle_remove_and_filenames() {
    let dir = tempfile::tempdir().unwrap();
    let game = dir.path().join("minecraft");
    std::fs::create_dir_all(game.join("mods")).unwrap();
    std::fs::write(game.join("mods/a.jar"), b"not really a jar").unwrap();
    std::fs::write(game.join("mods/readme.txt"), b"ignored").unwrap();
    let cm = ContentManager::new(&game, dir.path().join("content.json"));
    let items = cm.list(Some("fabric")).unwrap();
    assert_eq!(items.len(), 1);
    assert!(items[0].enabled);
    assert_eq!(items[0].title, "a");

    cm.set_enabled(ContentKind::Mod, "a.jar", false).unwrap();
    assert!(game.join("mods/a.jar.disabled").exists());
    let items = cm.list(None).unwrap();
    assert!(!items[0].enabled);
    assert_eq!(items[0].filename, "a.jar");

    assert!(cm.remove(ContentKind::Mod, "../instance.json").is_err());
    assert!(cm.set_enabled(ContentKind::Mod, "..\\x.jar", true).is_err());
    cm.remove(ContentKind::Mod, "a.jar").unwrap();
    assert!(cm.list(None).unwrap().is_empty());
}

#[tokio::test]
async fn identifies_files_on_curseforge_too() {
    let server = MockServer::start().await;
    let dir = tempfile::tempdir().unwrap();
    let mods = dir.path().join("minecraft/mods");
    std::fs::create_dir_all(&mods).unwrap();
    std::fs::write(mods.join("cf.jar"), b"cf jar").unwrap();
    std::fs::write(mods.join("mystery.jar"), b"nobody knows").unwrap();
    let print = launcher_providers::murmur::fingerprint(b"cf jar");
    let file = json!({ "id": 9, "modId": 4, "displayName": "CF 1.0", "fileName": "cf.jar", "releaseType": 1, "fileDate": "2026-01-01", "fileLength": 6,
        "downloadUrl": null, "gameVersions": [], "hashes": [], "dependencies": [], "fileFingerprint": print });
    Mock::given(method("POST")).and(path("/version_files")).respond_with(ResponseTemplate::new(200).set_body_json(json!({}))).mount(&server).await;
    Mock::given(method("POST")).and(path_regex("^/fingerprints.*")).respond_with(ResponseTemplate::new(200).set_body_json(json!({ "data": { "exactMatches": [{ "id": 4, "file": file.clone() }] } }))).mount(&server).await;
    Mock::given(method("POST")).and(path("/mods/files")).respond_with(ResponseTemplate::new(200).set_body_json(json!({ "data": [file] }))).mount(&server).await;
    Mock::given(method("POST")).and(path("/mods")).respond_with(ResponseTemplate::new(200).set_body_json(json!({ "data": [{ "id": 4, "name": "From CF", "slug": "x", "summary": "", "downloadCount": 1.0,
        "dateModified": "", "authors": [], "categories": [], "classId": 6, "links": {}, "logo": { "thumbnailUrl": "https://x/cf.png" } }] }))).mount(&server).await;
    let p = modrinth(&server).await;
    let cm = ContentManager::new(dir.path().join("minecraft"), dir.path().join("content.json"));
    launcher_mods::identify(&p, &cm, &cm.list(None).unwrap()).await.unwrap();
    assert!(cm.list(None).unwrap().iter().all(|i| i.source.is_none()), "no key, no CurseForge");
    p.curseforge.set_key(Some("k".into()));
    launcher_mods::identify(&p, &cm, &cm.list(None).unwrap()).await.unwrap();
    let items = cm.list(None).unwrap();
    let got: Vec<_> = items.iter().map(|i| (i.title.as_str(), i.icon_url.as_deref())).collect();
    assert_eq!(got, [("From CF", Some("https://x/cf.png")), ("mystery", None)]);
}

#[test]
fn listing_does_not_undo_what_is_recorded_meanwhile() {
    let dir = tempfile::tempdir().unwrap();
    let mods = dir.path().join("minecraft/mods");
    std::fs::create_dir_all(&mods).unwrap();
    std::fs::write(mods.join("a.jar"), b"a").unwrap();
    let cm = || ContentManager::new(dir.path().join("minecraft"), dir.path().join("content.json"));
    cm().list(None).unwrap();
    // A big new file keeps the listing busy hashing.
    std::fs::write(mods.join("big.jar"), vec![7u8; 60_000_000]).unwrap();
    let source = launcher_mods::Source {
        provider: launcher_providers::Provider::Modrinth,
        project_id: "P".into(),
        version_id: "V".into(),
        version_number: "1".into(),
        title: "A mod".into(),
        icon_url: None,
        dependencies: vec![],
    };
    std::thread::scope(|s| {
        s.spawn(|| cm().list(None).unwrap());
        std::thread::sleep(std::time::Duration::from_millis(15));
        cm().adopt(&[((launcher_providers::ContentKind::Mod, "a.jar".to_string()), source)].into()).unwrap();
    });
    assert!(cm().list(None).unwrap().iter().any(|i| i.title == "A mod"), "the match was lost");
}

#[tokio::test]
async fn sorts_mods_for_a_server() {
    let server = MockServer::start().await;
    let project = |id: &str, side: &str| json!({ "id": id, "slug": id, "title": id, "server_side": side });
    Mock::given(method("GET")).and(path("/projects")).respond_with(ResponseTemplate::new(200).set_body_json(json!([
        project("CLIENT", "unsupported"), project("LIB", "unsupported"), project("BOTH", "optional"), project("HM", "unknown")
    ]))).mount(&server).await;
    let item = |name: &str, project: Option<&str>, needs: Option<&str>, client_only: bool| launcher_mods::InstalledItem {
        kind: ContentKind::Mod,
        filename: format!("{name}.jar"),
        enabled: name != "off",
        size: 1,
        sha1: name.into(),
        title: name.into(),
        version: "1".into(),
        mod_id: None,
        icon_url: None,
        source: project.map(|p| launcher_mods::Source {
            provider: Provider::Modrinth,
            project_id: p.into(),
            version_id: "V".into(),
            version_number: "1".into(),
            title: name.into(),
            icon_url: None,
            dependencies: needs
                .map(|n| launcher_providers::Dependency { project_id: Some(n.into()), version_id: None, kind: launcher_providers::DependencyKind::Required })
                .into_iter()
                .collect(),
        }),
        description: String::new(),
        authors: String::new(),
        homepage: None,
        client_only,
        excludes: vec![],
        warnings: vec![],
    };
    let items = [
        item("minimap", Some("CLIENT"), None, false),
        item("lib", Some("LIB"), None, false),
        item("machines", Some("BOTH"), Some("LIB"), false),
        item("handmade", None, None, false),
        item("shader", Some("BOTH"), None, true),
        item("quiet", Some("HM"), None, false),
        item("off", Some("BOTH"), None, false),
        launcher_mods::InstalledItem { mod_id: Some("distanthorizons".into()), ..item("Distant Horizons", Some("BOTH"), None, false) },
    ];
    use launcher_mods::Side::*;
    let got = launcher_mods::sides(&modrinth(&server).await, &items).await;
    let sides: Vec<_> = got.iter().map(|m| (m.title.as_str(), m.side)).collect();
    assert_eq!(sides, [("minimap", Client), ("lib", Server), ("machines", Server), ("handmade", Unknown), ("shader", Client), ("quiet", Unknown), ("Distant Horizons", Client)]);
    assert_eq!(got[1].reason, "machines needs it.");
}

fn installed(id: &str, title: &str) -> launcher_mods::InstalledItem {
    launcher_mods::InstalledItem {
        kind: ContentKind::Mod,
        filename: format!("{id}.jar"),
        enabled: true,
        size: 1,
        sha1: String::new(),
        title: title.into(),
        version: "1".into(),
        mod_id: None,
        icon_url: None,
        source: Some(launcher_mods::Source {
            provider: Provider::Modrinth,
            project_id: id.into(),
            version_id: "v".into(),
            version_number: "1".into(),
            title: title.into(),
            icon_url: None,
            dependencies: vec![],
        }),
        description: String::new(),
        authors: String::new(),
        homepage: None,
        client_only: false,
        excludes: vec![],
        warnings: vec![],
    }
}

/// Twelve packs, all with `create`. Suggests only mods that fit, and reads the
/// packs once (the `expect`s below).
#[tokio::test]
async fn suggests_what_popular_packs_combine() {
    let server = MockServer::start().await;
    let hits: Vec<_> = (0..24)
        .map(|i| json!({ "project_id": format!("pack{i}"), "slug": "p", "title": "P", "downloads": if i == 23 { 10 } else { 5000 } }))
        .collect();
    Mock::given(path("/search")).respond_with(ResponseTemplate::new(200).set_body_json(json!({ "hits": hits, "offset": 0, "total_hits": 24 }))).expect(1).mount(&server).await;
    for i in 0..23 {
        let mods: &[&str] = if i < 12 { &["create", "addon", "lib", "clientonly", "old", "shader"] } else { &["a", "b", "c", "d", "e"] };
        let deps: Vec<_> = mods.iter().map(|m| json!({ "project_id": m, "dependency_type": "embedded" })).collect();
        let pack = format!("pack{i}");
        Mock::given(path(format!("/project/{pack}/version")))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!([mr_version("v", &pack, "1", "release", json!(deps), "2026-01-01")])))
            .expect(1)
            .mount(&server)
            .await;
    }
    let card = |id: &str, kind: &str, cat: &str, server_side: &str, game: &str| {
        json!({ "id": id, "slug": id, "title": id, "project_type": kind, "categories": [cat], "client_side": "required",
                "server_side": server_side, "game_versions": [game], "loaders": ["fabric"], "downloads": 7 })
    };
    Mock::given(path("/projects"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([
            card("addon", "mod", "technology", "required", "26.4.1"),
            card("lib", "mod", "library", "required", "26.4.1"),
            card("clientonly", "mod", "utility", "unsupported", "26.4.1"),
            card("old", "mod", "utility", "required", "1.20.1"),
            card("shader", "shader", "utility", "required", "26.4.1"),
        ])))
        .mount(&server)
        .await;
    let p = modrinth(&server).await;
    let dir = tempfile::tempdir().unwrap();
    let have = [installed("create", "Create")];
    let names = |s: &launcher_mods::Suggestions| {
        let mut n: Vec<String> = s.mods.iter().map(|m| m.id.clone()).collect();
        n.sort();
        n
    };

    let packs = launcher_mods::PackMods::new(dir.path());
    let s = packs.suggest(&p, &have, "26.4.1", "fabric", false).await.unwrap();
    assert_eq!((s.packs, s.known), (23, 1), "the pack with 10 downloads is left out");
    assert_eq!(names(&s), ["addon", "clientonly"]);
    assert_eq!((s.mods[0].with.as_str(), s.mods[0].both, s.mods[0].packs), ("Create", 12, 12));
    // From the file this time, for a Quilt server.
    let s = launcher_mods::PackMods::new(dir.path()).suggest(&p, &have, "26.4.1", "quilt", true).await.unwrap();
    assert_eq!(names(&s), ["addon"], "client-only mods stay off servers");
    // The same mod from another site isn't suggested again.
    let mut local = installed("x", "Addon");
    local.source = None;
    let s = packs.suggest(&p, &[have[0].clone(), local], "26.4.1", "fabric", false).await.unwrap();
    assert_eq!(names(&s), ["clientonly"]);
    // Nor one that an installed mod already contains.
    let mut create = installed("create", "Create");
    create.excludes = vec!["addon".into()];
    let s = packs.suggest(&p, &[create], "26.4.1", "fabric", false).await.unwrap();
    assert_eq!(names(&s), ["clientonly"]);
    assert!(packs.suggest(&p, &[], "26.4.1", "fabric", false).await.unwrap().mods.is_empty());
}
