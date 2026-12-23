//! Lock-free progress counters. Writers bump atomics; readers (the UI) take
//! snapshots at their own rate, so progress never floods a channel.

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

#[derive(Debug, Default)]
pub struct Progress {
    total_files: AtomicU64,
    expected_bytes: AtomicU64,
    downloaded_files: AtomicU64,
    skipped_files: AtomicU64,
    failed_files: AtomicU64,
    bytes: AtomicU64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ProgressSnapshot {
    pub total_files: u64,
    /// Bytes to fetch: known sizes, without files that turned out to be there already.
    pub expected_bytes: u64,
    pub downloaded_files: u64,
    pub skipped_files: u64,
    pub failed_files: u64,
    /// Bytes received from the network (includes retried transfers).
    pub bytes: u64,
}

impl ProgressSnapshot {
    pub fn finished_files(&self) -> u64 {
        self.downloaded_files + self.skipped_files + self.failed_files
    }

    /// 0.0..=1.0 by file count.
    pub fn fraction(&self) -> f64 {
        if self.total_files == 0 {
            1.0
        } else {
            self.finished_files() as f64 / self.total_files as f64
        }
    }
}

impl Progress {
    pub fn new() -> Self {
        Self::default()
    }

    /// Announce work done outside the engine, e.g. files unpacked from an archive.
    pub fn add_planned(&self, files: u64, bytes: u64) {
        self.total_files.fetch_add(files, Relaxed);
        self.expected_bytes.fetch_add(bytes, Relaxed);
    }
    pub(crate) fn add_bytes(&self, n: u64) {
        self.bytes.fetch_add(n, Relaxed);
    }
    pub fn file_downloaded(&self) {
        self.downloaded_files.fetch_add(1, Relaxed);
    }
    /// `size`: what `add_planned` counted for it, no longer expected.
    pub(crate) fn file_skipped(&self, size: u64) {
        self.expected_bytes.fetch_sub(size, Relaxed);
        self.skipped_files.fetch_add(1, Relaxed);
    }
    pub(crate) fn file_failed(&self) {
        self.failed_files.fetch_add(1, Relaxed);
    }

    pub fn snapshot(&self) -> ProgressSnapshot {
        ProgressSnapshot {
            total_files: self.total_files.load(Relaxed),
            expected_bytes: self.expected_bytes.load(Relaxed),
            downloaded_files: self.downloaded_files.load(Relaxed),
            skipped_files: self.skipped_files.load(Relaxed),
            failed_files: self.failed_files.load(Relaxed),
            bytes: self.bytes.load(Relaxed),
        }
    }
}

/// Bandwidth estimate from successive snapshots (exponentially smoothed).
#[derive(Debug)]
pub struct SpeedMeter {
    last_bytes: u64,
    last_at: Instant,
    bytes_per_sec: f64,
}

impl SpeedMeter {
    pub fn new(start_bytes: u64) -> Self {
        Self {
            last_bytes: start_bytes,
            last_at: Instant::now(),
            bytes_per_sec: 0.0,
        }
    }

    /// Feed the current byte counter; returns smoothed bytes/second.
    pub fn sample(&mut self, bytes: u64) -> f64 {
        let now = Instant::now();
        let dt = now.duration_since(self.last_at).max(Duration::from_millis(1));
        let instant = bytes.saturating_sub(self.last_bytes) as f64 / dt.as_secs_f64();
        self.bytes_per_sec = if self.bytes_per_sec == 0.0 {
            instant
        } else {
            self.bytes_per_sec * 0.7 + instant * 0.3
        };
        // Halving forever never reaches zero.
        if self.bytes_per_sec < 1.0 {
            self.bytes_per_sec = 0.0;
        }
        self.last_bytes = bytes;
        self.last_at = now;
        self.bytes_per_sec
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speed_reaches_zero_when_nothing_arrives() {
        let mut m = SpeedMeter::new(0);
        std::thread::sleep(Duration::from_millis(5));
        assert!(m.sample(1_000_000) > 1.0);
        for _ in 0..100 {
            m.sample(1_000_000);
        }
        assert_eq!(m.sample(1_000_000), 0.0);
    }

    #[test]
    fn files_already_there_are_not_expected() {
        let p = Progress::new();
        p.add_planned(2, 700);
        p.file_skipped(600);
        assert_eq!((p.snapshot().expected_bytes, p.snapshot().finished_files()), (100, 1));
    }
}
