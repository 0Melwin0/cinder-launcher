//! Download engine for the launcher.
//!
//! * one pooled HTTP client, global concurrency limit
//! * streaming to `<dest>.part` with incremental SHA-1/SHA-256, atomic rename
//! * resume via `Range`, retries with jittered exponential backoff, `Retry-After`
//! * mirror fallback, per-destination dedup, skip-if-valid
//! * content-addressed store with hard-link placement
//! * lock-free progress counters

mod engine;
mod error;
mod hash;
mod job;
mod progress;
mod store;

pub use engine::{BatchReport, Engine, EngineConfig, Outcome, VerifyExisting};
pub use error::DownloadError;
pub use hash::{hash_file, ExpectedHash};
pub use job::Job;
pub use progress::{Progress, ProgressSnapshot, SpeedMeter};
pub use store::{CasStore, Placement};
