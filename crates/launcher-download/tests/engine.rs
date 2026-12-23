use launcher_download::*;
use sha1::Digest;
use std::sync::Arc;
use std::time::Duration;
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn sha1_hex(data: &[u8]) -> String {
    hex::encode(sha1::Sha1::digest(data))
}

fn engine() -> Engine {
    Engine::new(EngineConfig {
        max_retries: 3,
        base_backoff: Duration::from_millis(5),
        max_backoff: Duration::from_millis(20),
        ..Default::default()
    })
    .unwrap()
}

#[tokio::test]
async fn downloads_and_verifies() {
    let server = MockServer::start().await;
    let body = b"hello world".to_vec();
    Mock::given(method("GET"))
        .and(path("/a"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(body.clone()))
        .expect(1)
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("x/y/a.bin");
    let job = Job::new(format!("{}/a", server.uri()), &dest)
        .sha1(sha1_hex(&body))
        .size(body.len() as u64);

    let e = engine();
    assert_eq!(e.download(job.clone()).await.unwrap(), Outcome::Downloaded);
    assert_eq!(std::fs::read(&dest).unwrap(), body);
    // Second run: already valid, no request (mock expects exactly 1).
    assert_eq!(e.download(job).await.unwrap(), Outcome::Skipped);
    assert!(!dest.with_extension("bin.part").exists());
}

#[tokio::test]
async fn hash_mismatch_fails_and_leaves_no_file() {
    let server = MockServer::start().await;
    Mock::given(path("/bad"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(b"corrupt".to_vec()))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("bad");
    let err = engine()
        .download(Job::new(format!("{}/bad", server.uri()), &dest).sha1(sha1_hex(b"good")))
        .await
        .unwrap_err();
    assert!(matches!(err, DownloadError::HashMismatch { .. }), "{err}");
    assert!(!dest.exists());
}

#[tokio::test]
async fn retries_server_errors_then_succeeds() {
    let server = MockServer::start().await;
    Mock::given(path("/flaky"))
        .respond_with(ResponseTemplate::new(503))
        .up_to_n_times(2)
        .mount(&server)
        .await;
    Mock::given(path("/flaky"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(b"ok".to_vec()))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("flaky");
    let out = engine()
        .download(Job::new(format!("{}/flaky", server.uri()), &dest).sha1(sha1_hex(b"ok")))
        .await
        .unwrap();
    assert_eq!(out, Outcome::Downloaded);
}

#[tokio::test]
async fn client_error_is_not_retried_and_mirror_is_used() {
    let server = MockServer::start().await;
    Mock::given(path("/missing"))
        .respond_with(ResponseTemplate::new(404))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(path("/mirror"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(b"m".to_vec()))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let job = Job::new(format!("{}/missing", server.uri()), dir.path().join("f"))
        .mirror(format!("{}/mirror", server.uri()))
        .sha1(sha1_hex(b"m"));
    assert_eq!(engine().download(job).await.unwrap(), Outcome::Downloaded);
}

#[tokio::test]
async fn resumes_partial_download() {
    let server = MockServer::start().await;
    let full = b"0123456789".to_vec();
    Mock::given(path("/r"))
        .and(header("range", "bytes=4-"))
        .respond_with(ResponseTemplate::new(206).set_body_bytes(full[4..].to_vec()))
        .expect(1)
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("r.bin");
    std::fs::write(dir.path().join("r.bin.part"), &full[..4]).unwrap();
    let job = Job::new(format!("{}/r", server.uri()), &dest)
        .sha1(sha1_hex(&full))
        .size(full.len() as u64);
    assert_eq!(engine().download(job).await.unwrap(), Outcome::Downloaded);
    assert_eq!(std::fs::read(&dest).unwrap(), full);
}

#[tokio::test]
async fn batch_dedups_and_reports_progress() {
    let server = MockServer::start().await;
    for i in 0..20 {
        Mock::given(path(format!("/f{i}")))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(format!("file{i}").into_bytes()))
            .expect(1)
            .mount(&server)
            .await;
    }
    let dir = tempfile::tempdir().unwrap();
    let mut jobs: Vec<Job> = (0..20)
        .map(|i| {
            Job::new(format!("{}/f{i}", server.uri()), dir.path().join(format!("f{i}")))
                .sha1(sha1_hex(format!("file{i}").as_bytes()))
        })
        .collect();
    jobs.push(jobs[0].clone()); // duplicate destination
    let progress = Arc::new(Progress::new());
    let report = engine().download_all(jobs, progress.clone()).await;
    assert!(report.is_success(), "{:?}", report.failed);
    assert_eq!(report.downloaded, 20);
    let snap = progress.snapshot();
    assert_eq!(snap.total_files, 20);
    assert_eq!(snap.downloaded_files, 20);
    assert_eq!(snap.fraction(), 1.0);
}

#[tokio::test]
async fn cas_store_places_by_hardlink() {
    let server = MockServer::start().await;
    let body = b"mod jar bytes".to_vec();
    Mock::given(path("/mod.jar"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(body.clone()))
        .expect(1)
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let store = CasStore::new(dir.path().join("store"));
    let sha = sha1_hex(&body);
    engine()
        .download(store.job(format!("{}/mod.jar", server.uri()), &sha, Some(body.len() as u64)))
        .await
        .unwrap();
    let a = dir.path().join("inst1/mods/mod.jar");
    let b = dir.path().join("inst2/mods/mod.jar");
    assert_eq!(store.place(&sha, &a).await.unwrap(), Placement::HardLink);
    assert_eq!(store.place(&sha, &b).await.unwrap(), Placement::HardLink);
    assert_eq!(store.place(&sha, &b).await.unwrap(), Placement::AlreadyPresent);
    assert_eq!(std::fs::read(&b).unwrap(), body);
}

#[tokio::test]
async fn speed_limit_slows_downloads() {
    let server = MockServer::start().await;
    let body = vec![7u8; 600 * 1024];
    Mock::given(method("GET"))
        .and(path("/big"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(body.clone()))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let e = engine();
    e.set_speed_limit(1024 * 1024); // 1 MiB/s: 600 KiB takes ~0.6 s
    let t = std::time::Instant::now();
    e.download(Job::new(format!("{}/big", server.uri()), dir.path().join("a"))).await.unwrap();
    let limited = t.elapsed();
    assert!(limited >= Duration::from_millis(450), "took {limited:?}");

    e.set_speed_limit(0);
    let t = std::time::Instant::now();
    e.download(Job::new(format!("{}/big", server.uri()), dir.path().join("b"))).await.unwrap();
    assert!(t.elapsed() < limited / 2, "unlimited took {:?}", t.elapsed());
}

#[tokio::test]
async fn host_key_is_sent_to_its_host_and_not_after_a_redirect_elsewhere() {
    let server = MockServer::start().await;
    let port = server.address().port();
    // Same server under two names: 127.0.0.1 has the key, localhost must not get it.
    Mock::given(path("/keyed"))
        .and(header("x-api-key", "secret"))
        .respond_with(ResponseTemplate::new(302).insert_header("location", format!("http://localhost:{port}/file")))
        .mount(&server)
        .await;
    Mock::given(path("/file")).respond_with(ResponseTemplate::new(200).set_body_bytes(b"ok".to_vec())).mount(&server).await;
    Mock::given(path("/locked")).respond_with(ResponseTemplate::new(401)).mount(&server).await;
    let dir = tempfile::tempdir().unwrap();
    let e = engine();
    e.set_host_key("127.0.0.1", "x-api-key", Some(" secret\n"));
    // The key also reaches an engine made for a repair.
    let e = e.with_verify(VerifyExisting::Hash);
    let dest = dir.path().join("f");
    e.download(Job::new(format!("{}/keyed", server.uri()), &dest)).await.unwrap();
    assert_eq!(std::fs::read(&dest).unwrap(), b"ok");
    let reqs = server.received_requests().await.unwrap();
    let last = reqs.iter().find(|r| r.url.path() == "/file").unwrap();
    assert!(!last.headers.contains_key("x-api-key"));

    let err = e.download(Job::new(format!("{}/locked", server.uri()), dir.path().join("g"))).await.unwrap_err();
    assert!(matches!(err, DownloadError::KeyNeeded { .. }), "{err}");
}

#[tokio::test]
async fn silent_site_gives_way_to_its_mirror() {
    let server = MockServer::start().await;
    let slow = ResponseTemplate::new(200).set_body_bytes(b"late".to_vec()).set_delay(std::time::Duration::from_secs(20));
    Mock::given(method("GET")).and(path("/down")).respond_with(slow).mount(&server).await;
    Mock::given(method("GET")).and(path("/mirror")).respond_with(ResponseTemplate::new(200).set_body_bytes(b"hello".to_vec())).mount(&server).await;
    Mock::given(method("GET")).and(path("/broken")).respond_with(ResponseTemplate::new(503)).mount(&server).await;
    let dir = tempfile::tempdir().unwrap();
    let cfg = EngineConfig {
        mirror_patience: std::time::Duration::from_millis(200),
        base_backoff: std::time::Duration::from_millis(1),
        max_retries: 1,
        ..Default::default()
    };
    let engine = Engine::new(cfg).unwrap();
    let started = std::time::Instant::now();
    let job = Job::new(format!("{}/down", server.uri()), dir.path().join("a")).mirror(format!("{}/mirror", server.uri()));
    assert_eq!(engine.download(job).await.unwrap(), Outcome::Downloaded);
    assert!(started.elapsed().as_secs() < 5);
    assert_eq!(std::fs::read(dir.path().join("a")).unwrap(), b"hello");
    // When both fail, the main address is the one to name.
    let job = Job::new(format!("{}/broken", server.uri()), dir.path().join("b")).mirror(format!("{}/missing", server.uri()));
    let err = engine.download(job).await.unwrap_err().to_string();
    assert!(err.contains("503") && err.contains("/broken"), "{err}");
}
