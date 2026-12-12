//! Transfer queue: job/part state machine, resumable checkpoints, statuses.
//!
//! Design rules (docs/ARCHITECTURE.md):
//! - Rust owns the truth; Kotlin only renders.
//! - Statuses are explicit and exhaustive, so the UI can never invent one:
//!   `Waiting`, `Running`, `Paused`, `Cooldown`, `NetworkWaiting`,
//!   `VaultLocked`, `Failed`, `Done`.
//! - Every transition is pure and unit-tested; time comes from a `Clock` so a
//!   flood wait can be simulated without sleeping.
//! - A resumed upload verifies what it claims (size + mtime fingerprint +
//!   prefix hash) instead of trusting the checkpoint, closing the failure mode
//!   observed in the reference desktop client (`docs/rea/telegram-drive.md` a).

#![forbid(unsafe_code)]

pub mod manifest;
pub mod upload;

pub use manifest::{
    from_planned, plan_from_reader, plan_parts, PartEntry, PartManifest, PlannedPart,
    MANIFEST_VERSION, MAX_PART_BYTES,
};
pub use upload::{
    drive, drive_to_completion, explain, manifest_from_json, manifest_json, plan_upload,
    source_still_matches, status_of, DriveOutcome, SharedClient, StopReason, UploadStatus,
    DEFAULT_PART_BYTES, MAX_PART_BYTES,
};

use serde::{Deserialize, Serialize};
use std::fmt;
use tg_core_types::{CoreError, CoreResult};

/// Clock abstraction so cooldowns are testable with virtual time.
pub trait Clock: Send + Sync {
    fn now_ms(&self) -> u64;
}

/// Real clock (milliseconds since the Unix epoch).
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now_ms(&self) -> u64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0)
    }
}

/// Deterministic clock for tests.
#[derive(Debug, Clone, Default)]
pub struct TestClock(std::sync::Arc<std::sync::atomic::AtomicU64>);

impl TestClock {
    pub fn at(ms: u64) -> Self {
        Self(std::sync::Arc::new(std::sync::atomic::AtomicU64::new(ms)))
    }
    pub fn advance(&self, ms: u64) {
        self.0.fetch_add(ms, std::sync::atomic::Ordering::Relaxed);
    }
}

impl Clock for TestClock {
    fn now_ms(&self) -> u64 {
        self.0.load(std::sync::atomic::Ordering::Relaxed)
    }
}

/// Lifecycle of one job (upload or download).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum JobState {
    Waiting,
    Running,
    Paused,
    Cooldown { until_ms: u64, reason: String },
    NetworkWaiting { since_ms: u64 },
    VaultLocked,
    Failed { reason: String, attempts: u32 },
    Done,
}

impl JobState {
    /// Terminal states never transition again.
    pub fn is_terminal(&self) -> bool {
        matches!(self, JobState::Done | JobState::Failed { .. })
    }

    /// Whether this state can start work right now.
    pub fn is_runnable(&self, now_ms: u64) -> bool {
        match self {
            JobState::Waiting | JobState::Running => true,
            JobState::Cooldown { until_ms, .. } => now_ms >= *until_ms,
            _ => false,
        }
    }

    /// Short key for storage and UI mapping (stable string).
    pub fn key(&self) -> &'static str {
        match self {
            JobState::Waiting => "waiting",
            JobState::Running => "running",
            JobState::Paused => "paused",
            JobState::Cooldown { .. } => "cooldown",
            JobState::NetworkWaiting { .. } => "network-waiting",
            JobState::VaultLocked => "vault-locked",
            JobState::Failed { .. } => "failed",
            JobState::Done => "done",
        }
    }
}

impl fmt::Display for JobState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            JobState::Cooldown { until_ms, reason } => {
                write!(f, "cooldown until {until_ms} ({reason})")
            }
            JobState::NetworkWaiting { since_ms } => {
                write!(f, "waiting for network since {since_ms}")
            }
            JobState::Failed { reason, attempts } => write!(f, "failed after {attempts}: {reason}"),
            other => f.write_str(other.key()),
        }
    }
}

/// What a resumed transfer needs to prove before it continues.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceFingerprint {
    pub size: u64,
    pub mtime_ms: Option<u64>,
}

impl SourceFingerprint {
    /// Racy-source guard: a source modified within `window_ms` of the upload
    /// start is never resumed (its mtime may not have changed again yet).
    pub fn is_racy(&self, upload_started_ms: u64, window_ms: u64) -> bool {
        match self.mtime_ms {
            Some(mtime) => mtime.saturating_add(window_ms) >= upload_started_ms,
            None => true,
        }
    }
}

/// A checkpoint of a resumable upload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Checkpoint {
    pub fingerprint: SourceFingerprint,
    /// Parts confirmed by Telegram, in order, 0..completed_parts.
    pub completed_parts: u32,
    pub total_parts: u32,
    /// SHA-256 (hex) of the confirmed prefix bytes as they were sent.
    pub prefix_sha256: String,
    pub started_ms: u64,
    pub updated_ms: u64,
}

/// Outcome of asking to resume.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResumeDecision {
    /// Continue from `from_part`.
    Continue { from_part: u32 },
    /// Discard the checkpoint and start over, with the reason.
    Restart(String),
}

/// Decide whether a checkpoint may be resumed. Pure function, fully testable.
pub fn decide_resume(
    checkpoint: Option<&Checkpoint>,
    current: &SourceFingerprint,
    observed_prefix_sha256: Option<&str>,
    now_ms: u64,
    session_max_age_ms: u64,
    racy_window_ms: u64,
) -> ResumeDecision {
    let Some(cp) = checkpoint else {
        return ResumeDecision::Restart("no checkpoint".into());
    };
    if cp.fingerprint.size != current.size || cp.fingerprint.mtime_ms != current.mtime_ms {
        return ResumeDecision::Restart("source changed (size/mtime)".into());
    }
    if cp.completed_parts == 0 {
        return ResumeDecision::Restart("nothing confirmed yet".into());
    }
    if cp.completed_parts > cp.total_parts {
        return ResumeDecision::Restart("checkpoint corrupt (completed > total)".into());
    }
    if now_ms.saturating_sub(cp.updated_ms) > session_max_age_ms {
        return ResumeDecision::Restart("checkpoint expired".into());
    }
    if current.is_racy(cp.started_ms, racy_window_ms) {
        return ResumeDecision::Restart("racy source (modified at upload start)".into());
    }
    match observed_prefix_sha256 {
        Some(observed) if observed.eq_ignore_ascii_case(&cp.prefix_sha256) => {
            ResumeDecision::Continue {
                from_part: cp.completed_parts,
            }
        }
        Some(_) => ResumeDecision::Restart("prefix hash mismatch".into()),
        None => ResumeDecision::Restart("prefix unavailable for verification".into()),
    }
}

/// Progress snapshot for the UI (bytes are authoritative in Rust).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Progress {
    pub total_bytes: u64,
    pub done_bytes: u64,
    pub total_parts: u32,
    pub done_parts: u32,
    pub state: JobState,
}

impl Progress {
    pub fn percent(&self) -> f64 {
        if self.total_bytes == 0 {
            return 0.0;
        }
        (self.done_bytes as f64 / self.total_bytes as f64) * 100.0
    }

    /// Bytes/second over an elapsed window; `None` before any progress.
    pub fn throughput_bps(&self, elapsed_ms: u64) -> Option<f64> {
        if elapsed_ms == 0 || self.done_bytes == 0 {
            return None;
        }
        Some(self.done_bytes as f64 / (elapsed_ms as f64 / 1000.0))
    }

    pub fn validate(&self) -> CoreResult<()> {
        if self.done_parts > self.total_parts {
            return Err(CoreError::Integrity("done_parts > total_parts".into()));
        }
        if self.done_bytes > self.total_bytes {
            return Err(CoreError::Integrity("done_bytes > total_bytes".into()));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: u64 = 60 * 60 * 1000;

    fn cp(completed: u32, total: u32) -> Checkpoint {
        Checkpoint {
            fingerprint: SourceFingerprint {
                size: 10,
                mtime_ms: Some(1_000),
            },
            completed_parts: completed,
            total_parts: total,
            prefix_sha256: "abc".into(),
            started_ms: 5_000,
            updated_ms: HOUR,
        }
    }

    fn same_fingerprint() -> SourceFingerprint {
        SourceFingerprint {
            size: 10,
            mtime_ms: Some(1_000),
        }
    }

    #[test]
    fn resumes_when_everything_matches() {
        let c = cp(3, 5);
        let d = decide_resume(
            Some(&c),
            &same_fingerprint(),
            Some("ABC"),
            2 * HOUR,
            12 * HOUR,
            2_000,
        );
        assert_eq!(d, ResumeDecision::Continue { from_part: 3 });
    }

    #[test]
    fn restarts_when_source_changed() {
        let c = cp(3, 5);
        let changed = SourceFingerprint {
            size: 11,
            mtime_ms: Some(1_000),
        };
        assert!(matches!(
            decide_resume(Some(&c), &changed, Some("abc"), 2 * HOUR, 12 * HOUR, 2_000),
            ResumeDecision::Restart(_)
        ));
    }

    #[test]
    fn restarts_on_prefix_mismatch() {
        let c = cp(3, 5);
        assert!(matches!(
            decide_resume(
                Some(&c),
                &same_fingerprint(),
                Some("different"),
                2 * HOUR,
                12 * HOUR,
                2_000
            ),
            ResumeDecision::Restart(_)
        ));
    }

    #[test]
    fn restarts_when_prefix_cannot_be_verified() {
        let c = cp(3, 5);
        assert!(matches!(
            decide_resume(
                Some(&c),
                &same_fingerprint(),
                None,
                2 * HOUR,
                12 * HOUR,
                2_000
            ),
            ResumeDecision::Restart(_)
        ));
    }

    #[test]
    fn restarts_when_checkpoint_expired() {
        let c = cp(3, 5);
        assert!(matches!(
            decide_resume(
                Some(&c),
                &same_fingerprint(),
                Some("abc"),
                20 * HOUR,
                12 * HOUR,
                2_000
            ),
            ResumeDecision::Restart(_)
        ));
    }

    #[test]
    fn restarts_on_racy_source() {
        // started 5_000 ms, mtime 4_000 ms, window 2_000 ms => racy
        let mut c = cp(3, 5);
        c.fingerprint.mtime_ms = Some(4_000);
        let current = SourceFingerprint {
            size: 10,
            mtime_ms: Some(4_000),
        };
        assert!(matches!(
            decide_resume(Some(&c), &current, Some("abc"), 2 * HOUR, 12 * HOUR, 2_000),
            ResumeDecision::Restart(_)
        ));
    }

    #[test]
    fn cooldown_becomes_runnable_at_deadline_not_before() {
        let s = JobState::Cooldown {
            until_ms: 10_000,
            reason: "FLOOD_WAIT_10".into(),
        };
        assert!(!s.is_runnable(9_999));
        assert!(s.is_runnable(10_000));
    }

    #[test]
    fn terminal_states_are_terminal() {
        assert!(JobState::Done.is_terminal());
        assert!(JobState::Failed {
            reason: "x".into(),
            attempts: 1
        }
        .is_terminal());
        assert!(!JobState::Waiting.is_terminal());
    }

    #[test]
    fn progress_percent_and_throughput() {
        let p = Progress {
            total_bytes: 1_000,
            done_bytes: 250,
            total_parts: 4,
            done_parts: 1,
            state: JobState::Running,
        };
        p.validate().unwrap();
        assert!((p.percent() - 25.0).abs() < f64::EPSILON);
        assert_eq!(p.throughput_bps(1_000), Some(250.0));
        assert_eq!(p.throughput_bps(0), None);
    }

    #[test]
    fn progress_validation_catches_overflow() {
        let bad = Progress {
            total_bytes: 10,
            done_bytes: 11,
            total_parts: 1,
            done_parts: 0,
            state: JobState::Running,
        };
        assert!(bad.validate().is_err());
    }

    #[test]
    fn state_keys_are_stable() {
        assert_eq!(JobState::Waiting.key(), "waiting");
        assert_eq!(
            JobState::Cooldown {
                until_ms: 1,
                reason: "r".into()
            }
            .key(),
            "cooldown"
        );
        assert_eq!(
            JobState::NetworkWaiting { since_ms: 1 }.key(),
            "network-waiting"
        );
        assert_eq!(JobState::VaultLocked.key(), "vault-locked");
    }
}
