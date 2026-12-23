//! Modpack import, update and export against a mock download server.

use launcher_download::{Engine, EngineConfig, Progress};
use launcher_modpacks::*;
use launcher_providers::{curseforge::CurseForge, modrinth::Modrinth, Providers};
use serde_json::json;
use sha1::Digest;
use std::io::Write;
use std::path::Path;
use std::sync::Arc;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn sha1(b: &[u8]) -> String {
    hex::encode(sha1::Sha1::digest(b))
}

/// Write an .mrpack: `files` are (path, content) served at `/dl/<name>`,
/// `overrides` are (zip path, content).
fn make_pack(dir: &Path, name: &str, version: &str, files: &[(&str, &[u8])], overrides: &[(&str, &[u8])]) -> std::path::PathBuf {
    let index = json!({
        "formatVersion": 1, "game": "minecraft", "versionId": version, "name": "Test Pack",
        "dependencies": { "minecraft": "26.4.1", "fabric-loader": "0.20.1" },
        "files": files.iter().map(|(p, b)| json!({
            "path": p, "hashes": { "sha1": sha1(b), "sha512": "00" },
            "downloads": [format!("https://cdn.modrinth.com/dl/{}", p.replace('/', "_"))], "fileSize": b.len()
        })).collect::<Vec<_>>()
    });
    let out = dir.join(name);
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&out).unwrap());
    let o = zip::write::SimpleFileOptions::default();
    zip.start_file("modrinth.index.json", o).unwrap();
    zip.write_all(index.to_string().as_bytes()).unwrap();
    for (p, b) in overrides {
        zip.start_file(*p, o).unwrap();
        zip.write_all(b).unwrap();
    }
    zip.finish().unwrap();
    out
}

/// Point a parsed pack's downloads at the mock server (the parser only
/// accepts https, which the mock doesn't speak).
async fn serve(server: &MockServer, info: &mut PackInfo, files: &[(&str, &[u8])]) {
    let tag = info.version.clone();
    for (p, b) in files {
        let route = format!("/dl/{tag}/{}", p.replace('/', "_"));
        Mock::given(method("GET")).and(path(route.clone())).respond_with(ResponseTemplate::new(200).set_body_bytes(b.to_vec())).mount(server).await;
    }
    for f in &mut info.files {
        f.urls = vec![format!("{}/dl/{tag}/{}", server.uri(), f.path.replace('/', "_"))];
    }
}

fn providers(server: &MockServer) -> Providers {
    let http = launcher_providers::http_client();
    Providers { modrinth: Modrinth::with_base(http.clone(), &server.uri()), curseforge: CurseForge::with_base(http, &server.uri(), None) }
}

fn engine() -> Engine {
    Engine::new(EngineConfig::default()).unwrap()
}

#[tokio::test]
async fn reads_mrpack_and_flags_odd_files() {
    let dir = tempfile::tempdir().unwrap();
    let index = json!({
        "formatVersion": 1, "game": "minecraft", "versionId": "2.0", "name": "Odd",
        "dependencies": { "minecraft": "1.20.1", "forge": "47.2.0" },
        "files": [
            { "path": "mods/a.jar", "hashes": { "sha1": "AA" }, "downloads": ["https://cdn.modrinth.com/a.jar"], "fileSize": 1 },
            { "path": "mods/server.jar", "hashes": { "sha1": "BB" }, "env": { "client": "unsupported", "server": "required" }, "downloads": ["https://cdn.modrinth.com/s.jar"], "fileSize": 1 },
            { "path": "mods/elsewhere.jar", "hashes": { "sha1": "CC" }, "downloads": ["https://files.example.net/e.jar"], "fileSize": 1 }
        ]
    });
    let p = dir.path().join("odd.mrpack");
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&p).unwrap());
    let o = zip::write::SimpleFileOptions::default();
    zip.start_file("modrinth.index.json", o).unwrap();
    zip.write_all(index.to_string().as_bytes()).unwrap();
    zip.start_file("overrides/config/x.toml", o).unwrap();
    zip.start_file("client-overrides/options.txt", o).unwrap();
    zip.finish().unwrap();

    let server = MockServer::start().await;
    let info = read_pack(&p, &providers(&server)).await.unwrap();
    assert_eq!(info.game_version, "1.20.1");
    assert_eq!(info.loader, Some(PackLoader { kind: "forge".into(), version: "47.2.0".into() }));
    assert_eq!(info.files.len(), 2, "server-only file left out");
    assert_eq!(info.files[0].sha1.as_deref(), Some("aa"));
    assert_eq!(info.skipped.len(), 1);
    assert_eq!(info.foreign_hosts, vec!["files.example.net".to_string()]);
    assert_eq!(info.override_count, 2);
}

#[tokio::test]
async fn refuses_paths_outside_the_instance() {
    let dir = tempfile::tempdir().unwrap();
    let index = json!({
        "formatVersion": 1, "game": "minecraft", "versionId": "1", "name": "Evil",
        "dependencies": { "minecraft": "1.20.1" },
        "files": [{ "path": "../../evil.exe", "hashes": { "sha1": "AA" }, "downloads": ["https://cdn.modrinth.com/x"], "fileSize": 1 }]
    });
    let p = dir.path().join("evil.mrpack");
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&p).unwrap());
    zip.start_file("modrinth.index.json", zip::write::SimpleFileOptions::default()).unwrap();
    zip.write_all(index.to_string().as_bytes()).unwrap();
    zip.finish().unwrap();
    let server = MockServer::start().await;
    let err = read_pack(&p, &providers(&server)).await.unwrap_err();
    assert!(err.to_string().contains("unsafe"), "{err}");
}

#[tokio::test]
async fn update_keeps_the_players_changes() {
    let dir = tempfile::tempdir().unwrap();
    let inst = dir.path().join("inst");
    let game = inst.join("minecraft");
    std::fs::create_dir_all(&game).unwrap();
    let server = MockServer::start().await;
    let p = providers(&server);

    // Version 1.
    let v1_files: &[(&str, &[u8])] = &[("mods/a.jar", b"A1"), ("mods/b.jar", b"B1"), ("mods/old.jar", b"OLD"), ("mods/edited.jar", b"E1")];
    let v1 = make_pack(dir.path(), "v1.mrpack", "1.0", v1_files, &[("overrides/config/a.toml", b"a=1"), ("overrides/config/b.toml", b"b=1"), ("overrides/evil/../../../x.txt", b"no")]);
    let mut info1 = read_pack(&v1, &p).await.unwrap();
    serve(&server, &mut info1, v1_files).await;
    let lock = install(&v1, &info1, &inst, &game, None, &engine(), Arc::new(Progress::new())).await.unwrap();
    assert_eq!(std::fs::read(game.join("mods/a.jar")).unwrap(), b"A1");
    assert_eq!(std::fs::read(game.join("config/b.toml")).unwrap(), b"b=1");
    assert!(!dir.path().join("x.txt").exists(), "unsafe override skipped");
    assert_eq!(lock.overrides.len(), 2);
    assert!(PackLock::load(&inst).is_some());

    // The player plays around.
    std::fs::write(game.join("config/a.toml"), b"a=mine").unwrap();
    std::fs::rename(game.join("mods/b.jar"), game.join("mods/b.jar.disabled")).unwrap();
    std::fs::write(game.join("mods/mine.jar"), b"MINE").unwrap();
    std::fs::write(game.join("mods/edited.jar"), b"PATCHED").unwrap();

    // Version 2: a and b change, c is new, old and edited are gone, configs change.
    let v2_files: &[(&str, &[u8])] = &[("mods/a.jar", b"A2"), ("mods/b.jar", b"B2"), ("mods/c.jar", b"C")];
    let v2 = make_pack(dir.path(), "v2.mrpack", "2.0", v2_files, &[("overrides/config/a.toml", b"a=2"), ("overrides/config/b.toml", b"b=2"), ("overrides/config/c.toml", b"c=2")]);
    let mut info2 = read_pack(&v2, &p).await.unwrap();
    serve(&server, &mut info2, v2_files).await;

    let old = PackLock::load(&inst).unwrap();
    let plan = plan_update(&old, &info2, &v2, &game).unwrap();
    assert_eq!(plan.added, vec!["mods/c.jar"]);
    assert_eq!(plan.updated, vec!["mods/a.jar", "mods/b.jar"]);
    assert_eq!(plan.removed, vec!["mods/old.jar"]);
    assert_eq!(plan.kept_changed, vec!["mods/edited.jar"]);
    assert_eq!(plan.configs_written, vec!["config/b.toml", "config/c.toml"]);
    assert_eq!(plan.configs_kept, vec!["config/a.toml"]);

    apply_update(&old, &info2, &v2, &inst, &game, None, &engine(), Arc::new(Progress::new())).await.unwrap();
    assert_eq!(std::fs::read(game.join("mods/a.jar")).unwrap(), b"A2");
    assert_eq!(std::fs::read(game.join("mods/b.jar.disabled")).unwrap(), b"B2", "stays disabled");
    assert!(!game.join("mods/b.jar").exists());
    assert_eq!(std::fs::read(game.join("mods/c.jar")).unwrap(), b"C");
    assert!(!game.join("mods/old.jar").exists());
    assert_eq!(std::fs::read(game.join("mods/edited.jar")).unwrap(), b"PATCHED");
    assert_eq!(std::fs::read(game.join("mods/mine.jar")).unwrap(), b"MINE");
    assert_eq!(std::fs::read(game.join("config/a.toml")).unwrap(), b"a=mine");
    assert_eq!(std::fs::read(game.join("config/b.toml")).unwrap(), b"b=2");
    assert!(!inst.join(".pack-update").exists());
    assert_eq!(PackLock::load(&inst).unwrap().version, "2.0");

    // A second update to the same version changes nothing.
    let again = plan_update(&PackLock::load(&inst).unwrap(), &info2, &v2, &game).unwrap();
    assert!(again.is_empty(), "{again:?}");
}

#[tokio::test]
async fn failed_download_leaves_the_instance_alone() {
    let dir = tempfile::tempdir().unwrap();
    let inst = dir.path().join("inst");
    let game = inst.join("minecraft");
    std::fs::create_dir_all(&game).unwrap();
    let server = MockServer::start().await;
    let p = providers(&server);
    let v1_files: &[(&str, &[u8])] = &[("mods/a.jar", b"A1")];
    let v1 = make_pack(dir.path(), "v1.mrpack", "1", v1_files, &[]);
    let mut info1 = read_pack(&v1, &p).await.unwrap();
    serve(&server, &mut info1, v1_files).await;
    install(&v1, &info1, &inst, &game, None, &engine(), Arc::new(Progress::new())).await.unwrap();

    let v2 = make_pack(dir.path(), "v2.mrpack", "2", &[("mods/a.jar", b"A2")], &[]);
    let mut info2 = read_pack(&v2, &p).await.unwrap();
    for f in &mut info2.files {
        f.urls = vec![format!("{}/missing", server.uri())];
    }
    let old = PackLock::load(&inst).unwrap();
    let e = Engine::new(EngineConfig { max_retries: 0, ..Default::default() }).unwrap();
    assert!(apply_update(&old, &info2, &v2, &inst, &game, None, &e, Arc::new(Progress::new())).await.is_err());
    assert_eq!(std::fs::read(game.join("mods/a.jar")).unwrap(), b"A1");
    assert_eq!(PackLock::load(&inst).unwrap().version, "1");
}

#[tokio::test]
async fn export_links_known_files_and_bundles_the_rest() {
    let dir = tempfile::tempdir().unwrap();
    let inst = dir.path().join("inst");
    let game = inst.join("minecraft");
    std::fs::create_dir_all(game.join("mods")).unwrap();
    std::fs::create_dir_all(game.join("config")).unwrap();
    std::fs::write(game.join("mods/known.jar"), b"KNOWN").unwrap();
    std::fs::write(game.join("mods/mine.jar"), b"MINE").unwrap();
    std::fs::write(game.join("mods/off.jar.disabled"), b"OFF").unwrap();
    std::fs::write(game.join("config/x.toml"), b"x=1").unwrap();
    std::fs::write(game.join("options.txt"), b"fov:90").unwrap();

    let server = MockServer::start().await;
    let known = sha1(b"KNOWN");
    Mock::given(method("POST"))
        .and(path("/version_files"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ known.clone(): {
            "id": "v1", "project_id": "p1", "name": "Known", "version_number": "1.0", "version_type": "release",
            "game_versions": ["26.4.1"], "loaders": ["fabric"], "date_published": "2026-01-01T00:00:00Z", "dependencies": [],
            "files": [{ "url": "https://cdn.modrinth.com/data/p1/versions/v1/known.jar", "filename": "known.jar", "size": 5, "primary": true,
                        "hashes": { "sha1": known, "sha512": "abc" } }]
        }})))
        .mount(&server)
        .await;
    let content = launcher_mods::ContentManager::new(&game, inst.join("content.json"));
    let items = content.list(Some("fabric")).unwrap();
    let opts = ExportOptions {
        format: PackFormat::Modrinth,
        name: "Mine".into(),
        version: "1.0".into(),
        summary: String::new(),
        author: String::new(),
        game_version: "26.4.1".into(),
        loader: Some(PackLoader { kind: "fabric".into(), version: "0.20.1".into() }),
        include: vec!["config".into(), "options.txt".into(), "mods".into()],
    };
    let out = dir.path().join("mine.mrpack");
    let r = export(&game, &items, &opts, &providers(&server), &out).await.unwrap();
    assert_eq!(r.linked, 1);
    assert_eq!(r.bundled, vec!["mods/mine.jar"]);
    assert_eq!(r.left_out, vec!["mods/off.jar"]);

    // The result reads back as a pack.
    let info = read_pack(&out, &providers(&server)).await.unwrap();
    assert_eq!(info.files.len(), 1);
    assert_eq!(info.files[0].path, "mods/known.jar");
    assert_eq!(info.loader.unwrap().kind, "fabric");
    assert_eq!(info.override_count, 3, "mine.jar, config/x.toml, options.txt (not the disabled jar, not known.jar)");
}
