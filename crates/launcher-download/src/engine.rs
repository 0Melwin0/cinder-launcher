//! The download engine: shared HTTP client, global concurrency limit,
//! streaming + hashing, resume, retries and mirrors.

use crate::error::DownloadError;
use crate::hash::{hash_file, hash_file_into, ExpectedHash, Hasher};
use crate::job::Job;
use crate::progress::Progress;
use futures::StreamExt;
use reqwest::{header, StatusCode};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex, RwLock, Weak};
use std::time::{Duration, Instant};
use tokio::io::AsyncWriteExt;
use tokio::sync::{Mutex, Semaphore};

/// How files that already exist at the destination are checked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VerifyExisting {
    /// Full hash check (default; catches corruption).
    Hash,
    /// Size only (much faster for huge asset sets; use when the user trusts the disk).
    Size,
}

#[derive(Clone, Debug)]
pub struct EngineConfig {
    /// Maximum simultaneous HTTP transfers across all batches.
    pub max_concurrent: usize,
    /// Retries per URL after the first attempt.
    pub max_retries: u32,
    pub base_backoff: Duration,
    pub max_backoff: Duration,
    pub connect_timeout: Duration,
    /// Maximum time between two received chunks.
    pub read_timeout: Duration,
    /// How long an address may take to start answering before a mirror is tried.
    pub mirror_patience: Duration,
    pub user_agent: String,
    pub verify_existing: VerifyExisting,
}

impl Default for EngineConfig {
    fn default() -> Self {
        Self {
            max_concurrent: 32,
            max_retries: 4,
            base_backoff: Duration::from_millis(250),
            max_backoff: Duration::from_secs(30),
            connect_timeout: Duration::from_secs(10),
            read_timeout: Duration::from_secs(30),
            mirror_patience: Duration::from_secs(5),
            user_agent: concat!("cinder-launcher/", env!("CARGO_PKG_VERSION")).to_string(),
            verify_existing: VerifyExisting::Hash,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Downloaded,
    /// Destination already existed and passed verification.
    Skipped,
}

#[derive(Debug, Default)]
pub struct BatchReport {
    pub downloaded: usize,
    pub skipped: usize,
    pub failed: Vec<(PathBuf, DownloadError)>,
}

impl BatchReport {
    pub fn is_success(&self) -> bool {
        self.failed.is_empty()
    }
}

/// Cheap to clone; all clones share one connection pool and concurrency limit.
#[derive(Clone)]
pub struct Engine {
    inner: Arc<Inner>,
}

/// An API key for one file host and its subdomains.
struct HostKey {
    domain: String,
    header: header::HeaderName,
    value: header::HeaderValue,
}

impl HostKey {
    /// HTTPS only, so the key is never sent in the clear (loopback is for tests).
    fn applies_to(&self, url: &reqwest::Url) -> bool {
        let Some(host) = url.host_str() else { return false };
        let ours = host == self.domain || host.strip_suffix(&self.domain).is_some_and(|h| h.ends_with('.'));
        ours && (url.scheme() == "https" || host == "127.0.0.1")
    }
}

const MAX_REDIRECTS: usize = 10;

struct Inner {
    client: reqwest::Client,
    /// Follows no redirects: used with `host_key`, whose header must be
    /// decided again for every hop.
    no_redirect: reqwest::Client,
    host_key: Arc<RwLock<Option<HostKey>>>,
    cfg: EngineConfig,
    permits: Semaphore,
    /// Per-destination locks so concurrent batches never write the same file twice.
    path_locks: StdMutex<HashMap<PathBuf, Weak<Mutex<()>>>>,
    /// Lifetime totals for bandwidth monitoring.
    global: Progress,
    /// Shared speed limit across all transfers.
    limiter: RateLimiter,
}

/// Token bucket shared by every transfer; 0 bytes/s means unlimited.
/// Up to one second's worth of data may burst.
struct RateLimiter {
    bytes_per_sec: AtomicU64,
    bucket: StdMutex<(Instant, f64)>,
}

impl RateLimiter {
    fn new() -> Self {
        Self { bytes_per_sec: AtomicU64::new(0), bucket: StdMutex::new((Instant::now(), 0.0)) }
    }

    /// How long to pause after receiving `n` bytes.
    fn take(&self, n: u64) -> Duration {
        let limit = self.bytes_per_sec.load(Ordering::Relaxed);
        if limit == 0 {
            return Duration::ZERO;
        }
        let limit = limit as f64;
        let mut b = self.bucket.lock().unwrap();
        let now = Instant::now();
        b.1 = (b.1 + now.duration_since(b.0).as_secs_f64() * limit).min(limit);
        b.0 = now;
        b.1 -= n as f64;
        if b.1 < 0.0 {
            Duration::from_secs_f64(-b.1 / limit)
        } else {
            Duration::ZERO
        }
    }
}

enum AttemptError {
    Retry {
        err: DownloadError,
        after: Option<Duration>,
    },
    Fatal(DownloadError),
}

impl Engine {
    pub fn new(cfg: EngineConfig) -> Result<Self, reqwest::Error> {
        let builder = || {
            reqwest::Client::builder()
                .user_agent(&cfg.user_agent)
                .connect_timeout(cfg.connect_timeout)
                .read_timeout(cfg.read_timeout)
                .pool_max_idle_per_host(cfg.max_concurrent)
                .pool_idle_timeout(Duration::from_secs(90))
                .tcp_nodelay(true)
        };
        let client = builder().build()?;
        let no_redirect = builder().redirect(reqwest::redirect::Policy::none()).build()?;
        Ok(Self {
            inner: Arc::new(Inner {
                client,
                no_redirect,
                host_key: Arc::default(),
                permits: Semaphore::new(cfg.max_concurrent.max(1)),
                cfg,
                path_locks: StdMutex::new(HashMap::new()),
                global: Progress::new(),
                limiter: RateLimiter::new(),
            }),
        })
    }

    /// An engine that checks existing files differently, sharing this one's
    /// connections and host key.
    pub fn with_verify(&self, verify_existing: VerifyExisting) -> Self {
        let cfg = EngineConfig { verify_existing, ..self.inner.cfg.clone() };
        Self {
            inner: Arc::new(Inner {
                client: self.inner.client.clone(),
                no_redirect: self.inner.no_redirect.clone(),
                host_key: self.inner.host_key.clone(),
                permits: Semaphore::new(cfg.max_concurrent.max(1)),
                cfg,
                path_locks: StdMutex::new(HashMap::new()),
                global: Progress::new(),
                limiter: RateLimiter::new(),
            }),
        }
    }

    /// Send `header: key` with downloads from `domain` and its subdomains, and
    /// nowhere else, even after a redirect. `None` stops sending it.
    pub fn set_host_key(&self, domain: &str, header: &'static str, key: Option<&str>) {
        let host_key = key.and_then(|k| {
            let mut value = header::HeaderValue::from_str(k.trim()).ok()?;
            value.set_sensitive(true);
            Some(HostKey { domain: domain.into(), header: header::HeaderName::from_static(header), value })
        });
        *self.inner.host_key.write().unwrap() = host_key;
    }

    /// Limit total download speed (bytes per second; 0 = unlimited). Takes
    /// effect immediately, also for transfers already running.
    pub fn set_speed_limit(&self, bytes_per_sec: u64) {
        let old = self.inner.limiter.bytes_per_sec.swap(bytes_per_sec, Ordering::Relaxed);
        if old != bytes_per_sec {
            *self.inner.limiter.bucket.lock().unwrap() = (Instant::now(), 0.0);
        }
    }

    pub fn speed_limit(&self) -> u64 {
        self.inner.limiter.bytes_per_sec.load(Ordering::Relaxed)
    }

    /// The shared HTTP client, for API calls that are not file downloads.
    pub fn client(&self) -> &reqwest::Client {
        &self.inner.client
    }

    pub fn config(&self) -> &EngineConfig {
        &self.inner.cfg
    }

    /// Lifetime counters across every batch.
    pub fn global_progress(&self) -> &Progress {
        &self.inner.global
    }

    /// Download a single file.
    pub async fn download(&self, job: Job) -> Result<Outcome, DownloadError> {
        let progress = Progress::new();
        progress.add_planned(1, job.size.unwrap_or(0));
        Arc::clone(&self.inner).run_job(job, Arc::new(progress)).await
    }

    /// Download many files concurrently. Jobs with the same destination are merged.
    /// Never fails as a whole: per-file failures are listed in the report.
    pub async fn download_all(&self, jobs: Vec<Job>, progress: Arc<Progress>) -> BatchReport {
        let mut seen = HashSet::new();
        let jobs: Vec<Job> = jobs
            .into_iter()
            .filter(|j| seen.insert(j.dest.clone()))
            .collect();
        progress.add_planned(
            jobs.len() as u64,
            jobs.iter().filter_map(|j| j.size).sum(),
        );

        // Bound the number of spawned tasks; the semaphore bounds network transfers.
        let width = self.inner.cfg.max_concurrent.max(1) * 2;
        let mut results = futures::stream::iter(jobs)
            .map(|job| {
                let inner = Arc::clone(&self.inner);
                let progress = Arc::clone(&progress);
                let dest = job.dest.clone();
                async move {
                    let res = tokio::spawn(inner.run_job(job, progress)).await;
                    (dest, res)
                }
            })
            .buffer_unordered(width);

        let mut report = BatchReport::default();
        while let Some((dest, res)) = results.next().await {
            match res {
                Ok(Ok(Outcome::Downloaded)) => report.downloaded += 1,
                Ok(Ok(Outcome::Skipped)) => report.skipped += 1,
                Ok(Err(e)) => report.failed.push((dest, e)),
                Err(join) => {
                    progress.file_failed();
                    report
                        .failed
                        .push((dest.clone(), DownloadError::io(dest, std::io::Error::other(join))))
                }
            }
        }
        report
    }
}

impl Inner {
    fn path_lock(&self, path: &Path) -> Arc<Mutex<()>> {
        let mut map = self.path_locks.lock().unwrap();
        if let Some(lock) = map.get(path).and_then(Weak::upgrade) {
            return lock;
        }
        if map.len() > 4096 {
            map.retain(|_, w| w.strong_count() > 0);
        }
        let lock = Arc::new(Mutex::new(()));
        map.insert(path.to_path_buf(), Arc::downgrade(&lock));
        lock
    }

    async fn run_job(self: Arc<Self>, job: Job, progress: Arc<Progress>) -> Result<Outcome, DownloadError> {
        let res = self.run_job_inner(&job, &progress).await;
        match &res {
            Ok(Outcome::Downloaded) => {
                progress.file_downloaded();
                self.global.file_downloaded();
            }
            Ok(Outcome::Skipped) => {
                progress.file_skipped(job.size.unwrap_or(0));
                self.global.file_skipped(0);
            }
            Err(e) => {
                tracing::warn!(dest = %job.dest.display(), error = %e, "download failed");
                progress.file_failed();
                self.global.file_failed();
            }
        }
        res
    }

    async fn run_job_inner(&self, job: &Job, progress: &Progress) -> Result<Outcome, DownloadError> {
        let lock = self.path_lock(&job.dest);
        let _guard = lock.lock().await;

        if !job.always_fetch && self.is_valid(job).await {
            return Ok(Outcome::Skipped);
        }
        if job.urls.is_empty() {
            return Err(DownloadError::NoUrls { path: job.dest.clone() });
        }
        if let Some(parent) = job.dest.parent() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(|e| DownloadError::io(parent, e))?;
        }
        let part = part_path(&job.dest);

        // Every round asks each address once, so a site that is down doesn't
        // use up all retries before its mirror gets a turn.
        let mut urls: Vec<&String> = job.urls.iter().collect();
        let mut first_err: Option<(&String, DownloadError)> = None;
        for attempt in 0..=self.cfg.max_retries {
            let mut wait = None;
            let mut left = Vec::new();
            for &url in &urls {
                // Only the first round is impatient: a slow site still gets its time.
                let patience = (attempt == 0 && urls.len() > 1).then_some(self.cfg.mirror_patience);
                let result = {
                    let _permit = self.permits.acquire().await.expect("semaphore never closed");
                    self.attempt(url, job, &part, progress, patience).await
                };
                let err = match result {
                    Ok(()) => return Ok(Outcome::Downloaded),
                    Err(AttemptError::Fatal(e)) => {
                        tracing::debug!(%url, error = %e, "fatal, not asking this address again");
                        e
                    }
                    Err(AttemptError::Retry { err, after }) => {
                        tracing::debug!(%url, attempt, error = %err, "retryable failure");
                        left.push(url);
                        wait = wait.max(after);
                        err
                    }
                };
                // Report the main address's problem; mirrors often just don't have the file.
                if first_err.as_ref().is_none_or(|(u, _)| *u == url) {
                    first_err = Some((url, err));
                }
            }
            urls = left;
            if urls.is_empty() {
                break;
            }
            if attempt < self.cfg.max_retries {
                tokio::time::sleep(wait.unwrap_or_else(|| self.backoff(attempt))).await;
            }
        }
        Err(first_err.expect("at least one attempt was made").1)
    }

    async fn is_valid(&self, job: &Job) -> bool {
        let Ok(meta) = tokio::fs::metadata(&job.dest).await else {
            return false;
        };
        if !meta.is_file() {
            return false;
        }
        if job.size.is_some_and(|s| s != meta.len()) {
            return false;
        }
        match (&job.hash, self.cfg.verify_existing) {
            (Some(expected), VerifyExisting::Hash) => matches!(
                hash_file(&job.dest, expected).await,
                Ok(actual) if actual == expected.hex()
            ),
            _ => true,
        }
    }

    fn backoff(&self, attempt: u32) -> Duration {
        let exp = self
            .cfg
            .base_backoff
            .saturating_mul(1u32 << attempt.min(16))
            .min(self.cfg.max_backoff);
        // Full jitter in [exp/2, exp] so retries from many tasks do not align.
        let half = exp / 2;
        half + Duration::from_millis(random_below(half.as_millis() as u64))
    }

    /// The key header for this URL, if one is set for its host.
    fn key_for(&self, url: &reqwest::Url) -> Option<(header::HeaderName, header::HeaderValue)> {
        let k = self.host_key.read().unwrap();
        k.as_ref().filter(|k| k.applies_to(url)).map(|k| (k.header.clone(), k.value.clone()))
    }

    async fn get(&self, url: &str, offset: u64) -> Result<reqwest::Response, reqwest::Error> {
        let range = |req: reqwest::RequestBuilder| match offset {
            0 => req,
            n => req.header(header::RANGE, format!("bytes={n}-")),
        };
        let Some(mut at) = reqwest::Url::parse(url).ok().filter(|u| self.key_for(u).is_some()) else {
            return range(self.client.get(url)).send().await;
        };
        for hop in 0.. {
            let mut req = range(self.no_redirect.get(at.clone()));
            if let Some((name, value)) = self.key_for(&at) {
                req = req.header(name, value);
            }
            let resp = req.send().await?;
            let next = resp
                .status()
                .is_redirection()
                .then(|| resp.headers().get(header::LOCATION)?.to_str().ok())
                .flatten()
                .and_then(|l| at.join(l).ok())
                .filter(|n| matches!(n.scheme(), "http" | "https"));
            match next {
                Some(n) if hop < MAX_REDIRECTS => at = n,
                // Not a redirect, or one that can't be followed: a 3xx is
                // reported as a failed status by the caller.
                _ => return Ok(resp),
            }
        }
        unreachable!()
    }

    async fn attempt(
        &self,
        url: &str,
        job: &Job,
        part: &Path,
        progress: &Progress,
        patience: Option<Duration>,
    ) -> Result<(), AttemptError> {
        let io = |e| AttemptError::Fatal(DownloadError::io(part, e));

        let mut offset = match tokio::fs::metadata(part).await {
            Ok(m) => m.len(),
            Err(_) => 0,
        };
        if job.size.is_some_and(|s| offset >= s) {
            // A complete-but-unrenamed or oversized part: start over.
            let _ = tokio::fs::remove_file(part).await;
            offset = 0;
        }

        let answer = self.get(url, offset);
        let resp = match patience {
            None => answer.await,
            Some(t) => tokio::time::timeout(t, answer)
                .await
                .map_err(|_| AttemptError::Retry { err: DownloadError::NoAnswer { url: url.into() }, after: Some(Duration::ZERO) })?,
        }
        .map_err(|e| classify_network(url, e))?;
        let status = resp.status();

        if status == StatusCode::RANGE_NOT_SATISFIABLE {
            let _ = tokio::fs::remove_file(part).await;
            return Err(AttemptError::Retry {
                err: DownloadError::Status { url: url.into(), status: status.as_u16() },
                after: Some(Duration::ZERO),
            });
        }
        if !status.is_success() {
            let err = match status {
                StatusCode::UNAUTHORIZED => DownloadError::KeyNeeded { url: url.into() },
                _ => DownloadError::Status { url: url.into(), status: status.as_u16() },
            };
            return Err(if is_retryable_status(status) {
                AttemptError::Retry { err, after: retry_after(&resp, self.cfg.max_backoff * 2) }
            } else {
                AttemptError::Fatal(err)
            });
        }

        let resuming = offset > 0 && status == StatusCode::PARTIAL_CONTENT;
        let (mut file, mut hasher) = if resuming {
            let hasher = match &job.hash {
                Some(h) => {
                    let mut hasher = h.hasher();
                    let p = part.to_path_buf();
                    let hasher = tokio::task::spawn_blocking(move || {
                        hash_file_into(&p, &mut hasher).map(|_| hasher)
                    })
                    .await
                    .map_err(|e| io(std::io::Error::other(e)))?
                    .map_err(io)?;
                    Some(hasher)
                }
                None => None,
            };
            let file = tokio::fs::OpenOptions::new().append(true).open(part).await.map_err(io)?;
            (file, hasher)
        } else {
            offset = 0;
            let file = tokio::fs::File::create(part).await.map_err(io)?;
            (file, job.hash.as_ref().map(ExpectedHash::hasher))
        };

        let mut written = offset;
        let mut stream = resp.bytes_stream();
        let mut buf = tokio::io::BufWriter::with_capacity(128 * 1024, &mut file);
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|e| classify_network(url, e))?;
            if let Some(h) = hasher.as_mut() {
                h.update(&chunk);
            }
            buf.write_all(&chunk).await.map_err(io)?;
            written += chunk.len() as u64;
            progress.add_bytes(chunk.len() as u64);
            self.global.add_bytes(chunk.len() as u64);
            let pause = self.limiter.take(chunk.len() as u64);
            if !pause.is_zero() {
                tokio::time::sleep(pause).await;
            }
        }
        buf.flush().await.map_err(io)?;
        drop(buf);
        drop(file);

        if let Some(expected) = job.size {
            if written != expected {
                let _ = tokio::fs::remove_file(part).await;
                return Err(AttemptError::Retry {
                    err: DownloadError::SizeMismatch { path: job.dest.clone(), expected, actual: written },
                    after: None,
                });
            }
        }
        if let (Some(expected), Some(hasher)) = (&job.hash, hasher) {
            let actual = finalize(hasher);
            if actual != expected.hex() {
                let _ = tokio::fs::remove_file(part).await;
                return Err(AttemptError::Retry {
                    err: DownloadError::HashMismatch {
                        path: job.dest.clone(),
                        expected: expected.hex().to_string(),
                        actual,
                    },
                    after: None,
                });
            }
        }

        tokio::fs::rename(part, &job.dest)
            .await
            .map_err(|e| AttemptError::Fatal(DownloadError::io(&job.dest, e)))
    }
}

fn finalize(h: Hasher) -> String {
    h.finalize_hex()
}

pub(crate) fn part_path(dest: &Path) -> PathBuf {
    let mut s = dest.as_os_str().to_owned();
    s.push(".part");
    PathBuf::from(s)
}

fn is_retryable_status(s: StatusCode) -> bool {
    s.is_server_error() || s == StatusCode::TOO_MANY_REQUESTS || s == StatusCode::REQUEST_TIMEOUT
}

fn classify_network(url: &str, e: reqwest::Error) -> AttemptError {
    let fatal = e.is_builder() || e.is_redirect();
    let err = DownloadError::Network { url: url.into(), source: e };
    if fatal {
        AttemptError::Fatal(err)
    } else {
        AttemptError::Retry { err, after: None }
    }
}

/// `Retry-After` in seconds (HTTP-date form is treated as absent), capped.
fn retry_after(resp: &reqwest::Response, cap: Duration) -> Option<Duration> {
    resp.headers()
        .get(header::RETRY_AFTER)?
        .to_str()
        .ok()?
        .trim()
        .parse::<u64>()
        .ok()
        .map(|s| Duration::from_secs(s).min(cap))
}

fn random_below(n: u64) -> u64 {
    use std::hash::BuildHasher;
    if n == 0 {
        return 0;
    }
    std::collections::hash_map::RandomState::new().hash_one(std::time::Instant::now()) % n
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_key_stays_on_its_domain() {
        let k = HostKey {
            domain: "forgecdn.net".into(),
            header: header::HeaderName::from_static("x-api-key"),
            value: header::HeaderValue::from_static("k"),
        };
        let yes = |u: &str| k.applies_to(&reqwest::Url::parse(u).unwrap());
        assert!(yes("https://edge.forgecdn.net/files/1/2/a.jar"));
        assert!(yes("https://forgecdn.net/a"));
        assert!(!yes("http://edge.forgecdn.net/a"), "never in the clear");
        assert!(!yes("https://evilforgecdn.net/a"));
        assert!(!yes("https://forgecdn.net.evil.com/a"));
        assert!(!yes("https://forgecdn.net@evil.com/a"));
        assert!(!yes("https://cdn.modrinth.com/a"));
    }
}
