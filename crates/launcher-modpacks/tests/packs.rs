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
        memory_mb: None,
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

fn make_zip(path: &Path, files: &[(&str, &[u8])]) {
    let mut zip = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
    for (n, b) in files {
        zip.start_file(*n, zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(b).unwrap();
    }
    zip.finish().unwrap();
}

#[tokio::test]
async fn imports_a_prism_export() {
    let server = MockServer::start().await;
    let dir = tempfile::tempdir().unwrap();
    let zip = dir.path().join("prism.zip");
    let index = |file: &str, name: &str, download: &str, update: &str| {
        format!("filename = '{file}'\nname = '{name}'\nside = 'both'\nx-prismlauncher-version-number = '1.2'\n[download]\n{download}\n[update.{update}]\n")
    };
    let here = index("here.jar", "Here", "mode = 'url'\nhash-format = 'sha512'\nhash = '00'\nurl = 'https://cdn.modrinth.com/h'", "modrinth") + "mod-id = 'H'\nversion = 'V'";
    let off = index("off.jar", "Off", "mode = 'metadata:curseforge'\nhash-format = 'sha1'\nhash = '00'", "curseforge") + "project-id = 7\nfile-id = 70";
    let away = index("away.jar", "Away", &format!("hash-format = 'sha512'\nhash = '{}'\nurl = 'https://cdn.modrinth.com/a'", hex::encode(sha2::Sha512::digest(b"away"))), "modrinth") + "mod-id = 'A'\nversion = 'W'";
    let gone = index("gone.jar", "Gone", "mode = 'metadata:curseforge'\nhash-format = 'sha1'\nhash = '00'", "curseforge") + "project-id = 8\nfile-id = 80";
    make_zip(&zip, &[
        ("My Pack/mmc-pack.json", br#"{"components":[{"uid":"org.lwjgl3","version":"3","dependencyOnly":true},{"uid":"net.minecraft","version":"1.21.1"},{"uid":"net.neoforged","version":"21.1.268"},{"uid":"custom.thing","cachedName":"Thing","version":"1"}],"formatVersion":1}"#),
        ("My Pack/instance.cfg", b"[General]\nname=My Pack\niconKey=pic\nOverrideMemory=true\nMaxMemAlloc=12000\nMinMemAlloc=512\nOverrideJavaArgs=true\nJvmArgs=-XX:+UseZGC\nOverrideCommands=true\nPreLaunchCommand=calc\n"),
        ("My Pack/pic.png", b"\x89PNG icon"),
        ("My Pack/.minecraft/mods/here.jar", b"here"),
        ("My Pack/.minecraft/mods/off.jar.disabled", b"off"),
        ("My Pack/.minecraft/mods/local.jar", b"local"),
        ("My Pack/.minecraft/options.txt", b"fov:1"),
        ("My Pack/.minecraft/mods/.index/here.pw.toml", here.as_bytes()),
        ("My Pack/.minecraft/mods/.index/off.pw.toml", off.as_bytes()),
        ("My Pack/.minecraft/mods/.index/away.pw.toml", away.as_bytes()),
        ("My Pack/.minecraft/mods/.index/gone.pw.toml", gone.as_bytes()),
    ]);
    let mut info = read_pack(&zip, &providers(&server)).await.unwrap();
    assert_eq!((info.format, info.name.as_str(), info.game_version.as_str()), (PackFormat::Prism, "My Pack", "1.21.1"));
    assert_eq!(info.loader, Some(PackLoader { kind: "neoforge".into(), version: "21.1.268".into() }));
    assert_eq!((info.memory_mb, info.min_memory_mb, info.jvm_args.as_str()), (Some(12000), Some(512), "-XX:+UseZGC"));
    assert_eq!(info.override_count, 4, "the index files don't count");
    assert_eq!(info.files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(), ["mods/away.jar"]);
    assert_eq!(info.unresolved[0].title, "Gone");
    assert!(info.skipped.iter().any(|s| s.starts_with("Thing")) && info.skipped.iter().any(|s| s.starts_with("launch commands")));
    assert_eq!(pack_icon(&zip, &info).unwrap(), b"\x89PNG icon");

    serve(&server, &mut info, &[("mods/away.jar", b"away")]).await;
    let inst = dir.path().join("inst");
    let game = inst.join("minecraft");
    std::fs::create_dir_all(&game).unwrap();
    let progress = Arc::new(Progress::new());
    let lock = install(&zip, &info, &inst, &game, None, &engine(), progress.clone()).await.unwrap();
    assert_eq!(progress.snapshot().fraction(), 1.0);
    assert!(!game.join("mods/.index").exists());
    assert_eq!(lock.files["mods/away.jar"], sha1(b"away"));
    assert_eq!(lock.still_missing(&game).len(), 1);
    let items = launcher_mods::ContentManager::new(&game, inst.join("content.json")).list(Some("neoforge")).unwrap();
    let seen: Vec<_> = items.iter().map(|i| (i.title.as_str(), i.enabled, i.source.as_ref().map(|s| s.project_id.as_str()))).collect();
    assert_eq!(seen, [("Away", true, Some("A")), ("Here", true, Some("H")), ("local", true, None), ("Off", false, Some("7"))]);

    // A damaged download is caught.
    info.files[0].sha512 = Some("bad".into());
    let other = dir.path().join("other");
    std::fs::create_dir_all(&other).unwrap();
    assert!(install(&zip, &info, &other, &other.join("minecraft"), None, &engine(), Arc::new(Progress::new())).await.unwrap_err().to_string().contains("checksum"));
}

#[tokio::test]
async fn curseforge_pack_without_a_key_can_be_completed_later() {
    let server = MockServer::start().await;
    let dir = tempfile::tempdir().unwrap();
    let zip = dir.path().join("cf.zip");
    make_zip(&zip, &[
        ("manifest.json", br#"{"minecraft":{"version":"1.21.1","modLoaders":[{"id":"neoforge-21.1.268","primary":true}],"recommendedRam":12000},"manifestType":"minecraftModpack","manifestVersion":1,"name":"CF","version":"1","author":"","files":[{"projectID":5,"fileID":50,"required":true},{"projectID":6,"fileID":60,"required":true}],"overrides":"overrides"}"#),
        ("modlist.html", b"<ul><li><a href=\"https://www.curseforge.com/projects/5\">Tom &amp; Co (by Tom)</a></li></ul>"),
        ("overrides/mods/local.jar", b"local"),
    ]);
    let keyless = providers(&server);
    let info = read_pack(&zip, &keyless).await.unwrap();
    assert_eq!(info.memory_mb, Some(12000));
    assert_eq!(info.unresolved.iter().map(|u| u.title.as_str()).collect::<Vec<_>>(), ["Tom & Co (by Tom)", "Project 6"]);
    let inst = dir.path().join("inst");
    let game = inst.join("minecraft");
    std::fs::create_dir_all(&game).unwrap();
    let lock = install(&zip, &info, &inst, &game, None, &engine(), Arc::new(Progress::new())).await.unwrap();
    assert_eq!((lock.missing.len(), lock.memory_mb), (2, Some(12000)));
    // Updating without a key must not look like the pack dropped its mods.
    assert!(plan_update(&lock, &info, &zip, &game).unwrap_err().to_string().contains("API key"));

    let file = |id: u64, project: u64, name: &str, url: serde_json::Value, sha: String| json!({ "id": id, "modId": project, "displayName": name, "fileName": format!("{name}.jar"),
        "releaseType": 1, "fileDate": "2026-01-01", "fileLength": 3, "downloadUrl": url, "gameVersions": ["1.21.1"], "hashes": [{ "value": sha, "algo": 1 }], "dependencies": [] });
    Mock::given(method("POST")).and(path("/mods/files")).respond_with(ResponseTemplate::new(200).set_body_json(json!({ "data": [
        file(50, 5, "tom", json!(format!("{}/tom.jar", server.uri())), sha1(b"tom")), file(60, 6, "web", json!(null), sha1(b"web")) ] }))).mount(&server).await;
    Mock::given(method("POST")).and(path("/mods")).respond_with(ResponseTemplate::new(200).set_body_json(json!({ "data": [
        { "id": 5, "name": "Tom", "slug": "tom", "summary": "", "downloadCount": 1.0, "dateModified": "2026-01-01", "authors": [], "categories": [], "classId": 6, "links": {}, "logo": { "thumbnailUrl": "https://x/i.png" } },
        { "id": 6, "name": "Web", "slug": "web", "summary": "", "downloadCount": 1.0, "dateModified": "2026-01-01", "authors": [], "categories": [], "classId": 6, "links": { "websiteUrl": "https://www.curseforge.com/minecraft/mc-mods/web" } } ] }))).mount(&server).await;
    Mock::given(method("GET")).and(path("/tom.jar")).respond_with(ResponseTemplate::new(200).set_body_bytes(b"tom".to_vec())).mount(&server).await;
    let keyed = providers(&server);
    keyed.curseforge.set_key(Some("k".into()));
    let left = fetch_missing(&inst, &game, &keyed, &engine(), Arc::new(Progress::new())).await.unwrap();
    assert_eq!(left.iter().map(|m| m.path.as_deref().unwrap()).collect::<Vec<_>>(), ["mods/web.jar"], "only the website has it");
    assert!(game.join("mods/tom.jar").is_file());
    let items = launcher_mods::ContentManager::new(&game, inst.join("content.json")).list(None).unwrap();
    assert_eq!(items.iter().find(|i| i.filename == "tom.jar").unwrap().icon_url.as_deref(), Some("https://x/i.png"));
    // Adding it by hand settles the list.
    std::fs::write(game.join("mods/web.jar"), b"web").unwrap();
    assert!(PackLock::load(&inst).unwrap().still_missing(&game).is_empty());
}
