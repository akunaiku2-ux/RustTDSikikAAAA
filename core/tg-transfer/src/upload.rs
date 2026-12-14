//! The resumable uploader: seal a file, plan its parts, upload them, keep a
//! manifest that survives a crash.
//!
//! ## Why this is a module and not a loop in the UI
//!
//! Every rule below exists because a phone upload gets interrupted: the screen
//! turns off, the network drops, Telegram answers `FLOOD_WAIT_37`, the user
//! force-stops the app. A transfer that cannot answer *"what do I do next?"*
//! after any of those is not resumable, it is optimistic.
//!
//! The design splits the problem in three:
//!
//! 1. **Planning** ([`plan_upload`]) - read the file once, hash it, produce a
//!    [`PartManifest`] with per-part digests. Pure: no network, no clock.
//! 2. **Driving** ([`drive`]) - call the wire client for each pending part,
//!    honour `Transient`/`FloodWait` by stopping cleanly with a resume
//!    deadline, and give up only on `Permanent`/`Auth`.
//! 3. **Reporting** ([`UploadStatus`]) - what the UI shows. Bytes come from the
//!    manifest, which is the only authority on what actually reached Telegram.
//!
//! ## The invariants that matter
//!
//! * A part is marked uploaded **only after** the wire returned a message id.
//!   Losing that message id loses the part; inventing it loses the file.
//! * A failure never silently skips a part. The manifest's `pending()` is the
//!   work queue, so a stopped upload resumes exactly where it stopped.
//! * `Permanent` and `Auth` are **not** retried. Retrying a `PEER_FLOOD` burns
//!   the account; retrying `AUTH_KEY_UNREGISTERED` spams a dead session.
//! * `FloodWait` is a *success* for this loop: it returns a resume deadline and
//!   the caller sleeps. Nothing is lost because nothing was consumed.
//!
//! What this module deliberately does **not** do: talk to a real socket. It
//! depends on [`TgClientAsync`] so every branch - including a 37-second flood
//! wait and a mid-file connection drop - is exercised in CI with a fake.

use std::io::{Read, Seek, SeekFrom};
use std::sync::Arc;

use tg_core_types::{ChannelId, CoreError, CoreResult};
use tg_telegram::{ErrorKind, PartUpload, TgClientAsync, TgError};

use crate::manifest::{from_planned, plan_from_reader, PartManifest, PlannedPart};

/// Default part size: 1.9 GB is the Telegram document ceiling, but a part that
/// big cannot be resumed cheaply on a phone, so the default is far smaller.
/// 512 KiB aligns with the TGCE record size and keeps a dropped connection to
/// a fraction of a percent of re-upload.
pub const DEFAULT_PART_BYTES: u64 = 512 * 1024;

/// Hard ceiling for one part, re-exported from the manifest so there is
/// exactly **one** definition (D-036): Telegram rejects documents above 2 GB,
/// and the manifest format rejects anything above this too.
pub use crate::manifest::MAX_PART_BYTES;

/// Why a drive stopped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StopReason {
    /// Every part has a message id. The upload is complete.
    Complete,
    /// The transport failed. Nothing was consumed; try again now.
    Transient(String),
    /// Telegram asked us to wait. `retry_after_secs` is authoritative.
    FloodWait { retry_after_secs: u64 },
    /// The server or the account says no. Retrying makes it worse.
    Permanent(String),
    /// The session is gone (revoked, password changed, key unregistered).
    Auth(String),
    /// `max_parts` was reached; the caller asked for a bounded batch.
    MoreParts,
    /// The source file changed under us. Continuing would upload a file that
    /// does not match the manifest's whole-file digest.
    SourceChanged(String),
}

impl StopReason {
    /// True when calling `drive` again without changing anything cannot help.
    pub fn is_fatal(&self) -> bool {
        matches!(
            self,
            Self::Permanent(_) | Self::Auth(_) | Self::SourceChanged(_)
        )
    }

    /// Seconds to sleep before trying again, when the server named one.
    pub fn retry_after_secs(&self) -> Option<u64> {
        match self {
            Self::FloodWait { retry_after_secs } => Some(*retry_after_secs),
            _ => None,
        }
    }

    pub fn key(&self) -> &'static str {
        match self {
            Self::Complete => "complete",
            Self::Transient(_) => "transient",
            Self::FloodWait { .. } => "flood_wait",
            Self::Permanent(_) => "permanent",
            Self::Auth(_) => "auth",
            Self::MoreParts => "more_parts",
            Self::SourceChanged(_) => "source_changed",
        }
    }
}

/// Progress for the UI. Every number here comes from the manifest, i.e. from
/// what Telegram actually acknowledged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UploadStatus {
    pub name: String,
    pub total_bytes: u64,
    pub total_parts: u32,
    pub uploaded_parts: u32,
    /// Bytes covered by parts that have a message id.
    pub uploaded_bytes: u64,
}

impl UploadStatus {
    pub fn percent(&self) -> f64 {
        if self.total_bytes == 0 {
            // A zero-byte file is complete as soon as its single part lands.
            if self.uploaded_parts > 0 {
                100.0
            } else {
                0.0
            }
        } else {
            100.0 * self.uploaded_bytes as f64 / self.total_bytes as f64
        }
    }

    pub fn is_complete(&self) -> bool {
        self.uploaded_parts == self.total_parts
    }
}

/// Read-and-hash one file into a manifest, without touching the network.
///
/// `part_bytes` is clamped to [`MAX_PART_BYTES`] and must be non-zero.
pub fn plan_upload(name: &str, path: &str, part_bytes: u64) -> CoreResult<PartManifest> {
    if part_bytes == 0 {
        return Err(CoreError::InvalidArgument(
            "part size must be greater than zero".into(),
        ));
    }
    if part_bytes > MAX_PART_BYTES {
        return Err(CoreError::InvalidArgument(format!(
            "part size {part_bytes} exceeds the {MAX_PART_BYTES}-byte ceiling"
        )));
    }
    let mut file = std::fs::File::open(path)
        .map_err(|e| CoreError::InvalidArgument(format!("cannot open source: {e}")))?;
    let meta = file
        .metadata()
        .map_err(|e| CoreError::InvalidArgument(format!("cannot stat source: {e}")))?;
    if !meta.is_file() {
        return Err(CoreError::InvalidArgument(
            "source is not a regular file".into(),
        ));
    }
    let total_bytes = meta.len();

    // Two passes are deliberate: a single pass would have to hash incrementally
    // in both directions, and a bug in that bookkeeping produces a manifest
    // that verifies wrongly at resume time - worse than reading the file twice.
    let whole_sha256 = sha256_of(&mut file)?;
    file.seek(SeekFrom::Start(0))
        .map_err(|e| CoreError::InvalidArgument(format!("cannot rewind source: {e}")))?;
    let planned: Vec<PlannedPart> = plan_from_reader(&mut file, total_bytes, part_bytes)?;
    from_planned(name, total_bytes, &whole_sha256, &planned)
}

fn sha256_of(file: &mut std::fs::File) -> CoreResult<String> {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1024 * 1024];
    loop {
        let n = file
            .read(&mut buf)
            .map_err(|e| CoreError::InvalidArgument(format!("cannot read source: {e}")))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

/// Read one part's plaintext back from disk, verifying it against the manifest.
///
/// The digest check is not paranoia: a resume happens hours later, and a file
/// edited in between must fail here rather than arrive at Telegram as garbage
/// that no later download can repair.
fn read_part_verified(path: &str, manifest: &PartManifest, index: u32) -> CoreResult<Vec<u8>> {
    let part = manifest
        .parts
        .iter()
        .find(|p| p.index == index)
        .ok_or_else(|| CoreError::InvalidArgument(format!("no part {index} in manifest")))?;
    if part.len > MAX_PART_BYTES {
        return Err(CoreError::InvalidArgument(
            "part exceeds the ceiling".into(),
        ));
    }
    let mut file = std::fs::File::open(path)
        .map_err(|e| CoreError::InvalidArgument(format!("cannot open source: {e}")))?;
    file.seek(SeekFrom::Start(part.offset))
        .map_err(|e| CoreError::InvalidArgument(format!("cannot seek source: {e}")))?;
    let mut bytes = vec![0u8; part.len as usize];
    file.read_exact(&mut bytes)
        .map_err(|e| CoreError::InvalidArgument(format!("source is shorter than planned: {e}")))?;
    use sha2::{Digest, Sha256};
    let digest: String = Sha256::digest(&bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if digest != part.sha256 {
        return Err(CoreError::InvalidArgument(format!(
            "part {index} changed on disk since it was planned"
        )));
    }
    Ok(bytes)
}

/// The outcome of one `drive` call.
#[derive(Debug, Clone)]
pub struct DriveOutcome {
    pub status: UploadStatus,
    pub stop: StopReason,
    /// Number of parts that got a message id during **this** call.
    pub uploaded_now: u32,
}

/// Upload pending parts until done, stopped, or `max_parts` reached.
///
/// `max_parts` bounds one call so the caller can yield to the UI between
/// batches: a 1.9 GB file at 512 KiB is ~3,800 parts, and holding a coroutine
/// for all of them makes cancellation unusable.
pub async fn drive(
    client: &dyn TgClientAsync,
    manifest: &mut PartManifest,
    channel: ChannelId,
    path: &str,
    max_parts: u32,
) -> CoreResult<DriveOutcome> {
    manifest.validate()?;
    let mut uploaded_now = 0u32;
    let mut stop = StopReason::Complete;

    // Snapshot the work queue: `pending()` borrows the manifest, and marking a
    // part uploaded mutates it. Indices, not references.
    let queue: Vec<u32> = manifest.pending().iter().map(|p| p.index).collect();
    if queue.is_empty() {
        return Ok(DriveOutcome {
            status: status_of(manifest),
            stop: StopReason::Complete,
            uploaded_now: 0,
        });
    }

    for (done, index) in queue.into_iter().enumerate() {
        if done as u32 >= max_parts {
            stop = StopReason::MoreParts;
            break;
        }
        let part = manifest
            .parts
            .iter()
            .find(|p| p.index == index)
            .ok_or_else(|| CoreError::InvalidArgument("manifest lost a part".into()))?
            .clone();

        // Re-verify against disk before spending bandwidth.
        let bytes = match read_part_verified(path, manifest, index) {
            Ok(b) => b,
            Err(e) => {
                stop = StopReason::SourceChanged(e.to_string());
                break;
            }
        };

        let upload = PartUpload {
            channel,
            name: format!("{}#{:05}", manifest.name, index),
            size: part.len,
        };

        match client.upload_part(&upload, bytes).await {
            Ok(doc) => {
                // `mark_uploaded` also asserts the part was pending; a bug that
                // re-uploads would otherwise overwrite a good message id.
                manifest.mark_uploaded(index, doc.message.0)?;
                uploaded_now += 1;
            }
            Err(e) => {
                stop = match e.kind {
                    ErrorKind::Transient => StopReason::Transient(e.message),
                    ErrorKind::RateLimit => StopReason::FloodWait {
                        // The server's number is authoritative; the fallback is
                        // a floor, not a guess we prefer.
                        retry_after_secs: e.retry_after_secs.unwrap_or(1).max(1),
                    },
                    ErrorKind::Permanent => StopReason::Permanent(e.message),
                    ErrorKind::Auth => StopReason::Auth(e.message),
                };
                break;
            }
        }
    }

    Ok(DriveOutcome {
        status: status_of(manifest),
        stop,
        uploaded_now,
    })
}

/// Upload every part, sleeping through flood waits, up to `attempts` failures.
///
/// This is what a background job calls; it can sleep for a minute. `max_sleep`
/// caps a single wait so a caller that cannot afford a long sleep still makes
/// progress on the next call.
pub async fn drive_to_completion(
    client: &dyn TgClientAsync,
    manifest: &mut PartManifest,
    channel: ChannelId,
    path: &str,
    batch_parts: u32,
    attempts: u32,
    max_sleep: std::time::Duration,
) -> CoreResult<DriveOutcome> {
    let mut remaining_attempts = attempts.max(1);
    loop {
        let outcome = drive(client, manifest, channel, path, batch_parts).await?;
        match &outcome.stop {
            StopReason::Complete | StopReason::MoreParts => {
                if outcome.status.is_complete() {
                    return Ok(outcome);
                }
                // `MoreParts` with work left: loop immediately, no sleep.
            }
            StopReason::FloodWait { retry_after_secs } => {
                let sleep = std::time::Duration::from_secs(*retry_after_secs).min(max_sleep);
                if !sleep.is_zero() {
                    tokio::time::sleep(sleep).await;
                }
                // A flood wait is not a failure of ours; do not burn an attempt.
            }
            StopReason::Transient(_) => {
                remaining_attempts -= 1;
                if remaining_attempts == 0 {
                    return Ok(outcome);
                }
            }
            StopReason::Permanent(_) | StopReason::Auth(_) | StopReason::SourceChanged(_) => {
                return Ok(outcome)
            }
        }
    }
}

/// Progress derived from the manifest - never from a counter the caller keeps.
pub fn status_of(manifest: &PartManifest) -> UploadStatus {
    UploadStatus {
        name: manifest.name.clone(),
        total_bytes: manifest.total_bytes,
        total_parts: manifest.parts.len() as u32,
        uploaded_parts: manifest
            .parts
            .iter()
            .filter(|p| p.message.is_some())
            .count() as u32,
        uploaded_bytes: manifest
            .parts
            .iter()
            .filter(|p| p.message.is_some())
            .map(|p| p.len)
            .sum(),
    }
}

/// A shared client handle, so a background job can hold one without borrowing
/// the caller's.
pub type SharedClient = Arc<dyn TgClientAsync>;

/// Convenience: the manifest JSON a caller persists next to the sealed file.
pub fn manifest_json(manifest: &PartManifest) -> CoreResult<String> {
    manifest.to_json()
}

/// Restore a manifest, re-validating it. Corrupt or tampered JSON is a typed
/// error, never a partially-populated manifest.
pub fn manifest_from_json(text: &str) -> CoreResult<PartManifest> {
    PartManifest::from_json(text).and_then(|m| {
        m.validate()?;
        Ok(m)
    })
}

/// Does a restored manifest still describe the file on disk?
///
/// Returns `Ok(false)` when the size or whole-file digest differs, so a caller
/// can refuse to resume instead of producing a file that downloads but is
/// wrong.
/// The cheap half of [`source_still_matches`]: same name, same size.
///
/// Used on a resume, where the expensive half would be paid once per batch. It is
/// not a weaker guarantee by accident: `drive` re-reads and re-hashes every part just
/// before posting it, so a file that changed in the middle is caught part by part —
/// which is where the bytes actually come from.
pub fn source_shape_still_matches(manifest: &PartManifest, path: &str) -> CoreResult<bool> {
    let file = std::fs::File::open(path)
        .map_err(|e| CoreError::InvalidArgument(format!("cannot open source: {e}")))?;
    let meta = file
        .metadata()
        .map_err(|e| CoreError::InvalidArgument(format!("cannot stat source: {e}")))?;
    Ok(meta.is_file() && meta.len() == manifest.total_bytes)
}

pub fn source_still_matches(manifest: &PartManifest, path: &str) -> CoreResult<bool> {
    let mut file = std::fs::File::open(path)
        .map_err(|e| CoreError::InvalidArgument(format!("cannot open source: {e}")))?;
    let meta = file
        .metadata()
        .map_err(|e| CoreError::InvalidArgument(format!("cannot stat source: {e}")))?;
    if meta.len() != manifest.total_bytes {
        return Ok(false);
    }
    let digest = sha256_of(&mut file)?;
    manifest.source_matches(meta.len(), &digest)
}

/// Map a Telegram error onto a user-facing sentence. Never echoes the input.
pub fn explain(error: &TgError) -> String {
    match error.kind {
        ErrorKind::RateLimit => match error.retry_after_secs {
            Some(s) => format!("Telegram asked to wait {s}s before continuing"),
            None => "Telegram asked to wait before continuing".to_string(),
        },
        ErrorKind::Auth => "The Telegram session is no longer valid; sign in again".to_string(),
        ErrorKind::Permanent => format!("Telegram rejected the upload: {}", error.message),
        ErrorKind::Transient => "The connection dropped; the upload can resume".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::Mutex;
    use tg_core_types::MessageId;

    /// The bug this guards against was found by reading, not by a test: the
    /// verification call passed `&mut manifest.clone()` to `drive`, so the upload
    /// succeeded and every message id was written to a temporary that was dropped
    /// on the next line. The fetch-back then asked for message 0.
    ///
    /// A test cannot reach the caller's mistake directly, but it can pin the
    /// contract that mistake violated: `drive` leaves the ids **on the manifest it
    /// was given**. Anyone who passes a clone finds this test still green and their
    /// ids still missing — so the test also documents where to look.
    #[tokio::test]
    async fn drive_records_message_ids_on_the_manifest_it_is_given() {
        let dir = std::env::temp_dir().join(format!("tgdrive-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("sealed.bin");
        std::fs::write(&path, vec![7u8; 600 * 1024]).unwrap();

        let mut manifest = plan_upload("sealed.bin", path.to_str().unwrap(), 512 * 1024).unwrap();
        let wire = FakeWire::new();
        let rt = drive(
            &wire,
            &mut manifest,
            ChannelId(1),
            path.to_str().unwrap(),
            64,
        )
        .await;
        assert!(rt.is_ok(), "drive failed: {rt:?}");

        // Two parts (600 KiB at 512 KiB). Both must have an id *here*, on the
        // caller's manifest, not on a copy.
        assert_eq!(manifest.parts.len(), 2, "expected two parts");
        for part in &manifest.parts {
            assert!(
                part.message.is_some(),
                "part {} has no message id on the passed manifest — \
                 was it handed a clone?",
                part.index
            );
        }
        // And the status derived from it agrees.
        assert_eq!(status_of(&manifest).uploaded_parts, 2);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// A wire client that can be told exactly how to misbehave.
    struct FakeWire {
        /// Errors to return before succeeding, in order.
        script: Mutex<Vec<TgError>>,
        /// Every (name, size) it was asked to upload, in order.
        calls: Mutex<Vec<(String, u64)>>,
        uploads: AtomicU64,
    }

    impl FakeWire {
        fn new() -> Self {
            Self {
                script: Mutex::new(Vec::new()),
                calls: Mutex::new(Vec::new()),
                uploads: AtomicU64::new(0),
            }
        }

        fn with_errors(errors: Vec<TgError>) -> Self {
            let w = Self::new();
            *w.script.lock().unwrap() = errors;
            w
        }

        fn call_count(&self) -> usize {
            self.calls.lock().unwrap().len()
        }
    }

    impl TgClientAsync for FakeWire {
        fn upload_part<'a>(
            &'a self,
            part: &'a PartUpload,
            bytes: Vec<u8>,
        ) -> tg_telegram::BoxFuture<'a, Result<tg_telegram::DocumentRef, TgError>> {
            Box::pin(async move {
                self.calls
                    .lock()
                    .unwrap()
                    .push((part.name.clone(), bytes.len() as u64));
                if let Some(err) = self.script.lock().unwrap().pop() {
                    return Err(err);
                }
                let n = self.uploads.fetch_add(1, Ordering::Relaxed) + 1;
                Ok(tg_telegram::DocumentRef {
                    channel: part.channel,
                    message: MessageId(n as i64),
                    size: part.size,
                    file_id: None,
                })
            })
        }

        fn download_range<'a>(
            &'a self,
            _doc: &'a tg_telegram::DocumentRef,
            _remote: &'a tg_telegram::live::RemoteDocument,
            _offset: u64,
            _length: u64,
        ) -> tg_telegram::BoxFuture<'a, Result<Vec<u8>, TgError>> {
            Box::pin(async { Ok(Vec::new()) })
        }

        fn delete_messages<'a>(
            &'a self,
            _messages: &'a [MessageId],
        ) -> tg_telegram::BoxFuture<'a, Result<usize, TgError>> {
            Box::pin(async { Ok(0) })
        }
    }

    struct TempDir(std::path::PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let p = std::env::temp_dir().join(format!(
                "tgupload-{tag}-{}-{:?}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            std::fs::create_dir_all(&p).unwrap();
            Self(p)
        }
        fn file(&self, name: &str, bytes: &[u8]) -> String {
            let p = self.0.join(name);
            std::fs::write(&p, bytes).unwrap();
            p.to_string_lossy().to_string()
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn err(kind: ErrorKind, message: &str, retry: Option<u64>) -> TgError {
        TgError {
            kind,
            message: message.into(),
            retry_after_secs: retry,
        }
    }

    #[test]
    fn planning_hashes_the_file_and_every_part() {
        let dir = TempDir::new("plan");
        let bytes: Vec<u8> = (0..100_000u32).map(|i| (i % 251) as u8).collect();
        let path = dir.file("data.bin", &bytes);
        let m = plan_upload("data.bin", &path, 40_000).unwrap();
        assert_eq!(m.total_bytes, 100_000);
        assert_eq!(m.parts.len(), 3);
        assert_eq!(m.parts[0].len, 40_000);
        assert_eq!(m.parts[2].len, 20_000);
        // Every part digest covers exactly its own bytes.
        use sha2::{Digest, Sha256};
        for p in &m.parts {
            let want: String =
                Sha256::digest(&bytes[p.offset as usize..(p.offset + p.len) as usize])
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect();
            assert_eq!(p.sha256, want, "part {}", p.index);
        }
        // And the whole-file digest matches the manifest field.
        let whole: String = Sha256::digest(&bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        assert_eq!(m.whole_sha256, whole);
    }

    #[test]
    fn planning_a_zero_byte_file_yields_one_empty_part() {
        let dir = TempDir::new("zero");
        let path = dir.file("empty.bin", &[]);
        let m = plan_upload("empty.bin", &path, 1024).unwrap();
        assert_eq!(m.parts.len(), 1);
        assert_eq!(m.parts[0].len, 0);
        assert!(m.validate().is_ok());
    }

    #[test]
    fn planning_rejects_a_zero_part_size_and_a_missing_file() {
        let dir = TempDir::new("reject");
        let path = dir.file("x.bin", b"abc");
        assert!(plan_upload("x.bin", &path, 0).is_err());
        assert!(plan_upload("x.bin", &path, MAX_PART_BYTES + 1).is_err());
        assert!(plan_upload("x.bin", "/nope/missing.bin", 1024).is_err());
        // A directory is not a file.
        assert!(plan_upload("d", &dir.0.to_string_lossy(), 1024).is_err());
    }

    #[tokio::test]
    async fn a_full_upload_marks_every_part_and_is_complete() {
        let dir = TempDir::new("full");
        let bytes: Vec<u8> = (0..30_000u32).map(|i| (i % 7) as u8).collect();
        let path = dir.file("f.bin", &bytes);
        let mut m = plan_upload("f.bin", &path, 10_000).unwrap();
        let wire = FakeWire::new();
        let out = drive(&wire, &mut m, ChannelId(1), &path, 100)
            .await
            .unwrap();
        assert_eq!(out.stop, StopReason::Complete);
        assert_eq!(out.uploaded_now, 3);
        assert!(out.status.is_complete());
        assert_eq!(out.status.uploaded_bytes, 30_000);
        assert_eq!(out.status.percent(), 100.0);
        // Names carry the index so a human can find a part in Telegram.
        let calls = wire.calls.lock().unwrap();
        assert_eq!(calls[0].0, "f.bin#00000");
        assert_eq!(calls[2].0, "f.bin#00002");
        assert_eq!(calls[2].1, 10_000);
    }

    #[tokio::test]
    async fn a_transient_failure_stops_without_consuming_the_part() {
        let dir = TempDir::new("transient");
        let bytes = vec![9u8; 20_000];
        let path = dir.file("f.bin", &bytes);
        let mut m = plan_upload("f.bin", &path, 10_000).unwrap();
        let wire = FakeWire::with_errors(vec![err(ErrorKind::Transient, "reset", None)]);
        let out = drive(&wire, &mut m, ChannelId(1), &path, 100)
            .await
            .unwrap();
        assert!(matches!(out.stop, StopReason::Transient(_)));
        assert_eq!(out.uploaded_now, 0);
        // Nothing was marked, so the same part is still pending.
        assert_eq!(m.pending().len(), 2);
        assert!(!out.stop.is_fatal());
        // And a retry picks up exactly where it stopped.
        let out = drive(&wire, &mut m, ChannelId(1), &path, 100)
            .await
            .unwrap();
        assert_eq!(out.stop, StopReason::Complete);
        assert_eq!(m.parts[0].message, Some(1), "first part got message 1");
        assert_eq!(m.parts[1].message, Some(2));
    }

    #[tokio::test]
    async fn a_flood_wait_reports_the_servers_deadline() {
        let dir = TempDir::new("flood");
        let path = dir.file("f.bin", &vec![1u8; 10_000]);
        let mut m = plan_upload("f.bin", &path, 10_000).unwrap();
        let wire =
            FakeWire::with_errors(vec![err(ErrorKind::RateLimit, "FLOOD_WAIT_37", Some(37))]);
        let out = drive(&wire, &mut m, ChannelId(1), &path, 100)
            .await
            .unwrap();
        assert_eq!(out.stop.retry_after_secs(), Some(37));
        assert_eq!(out.stop.key(), "flood_wait");
        assert!(!out.stop.is_fatal(), "a flood wait is survivable");
        assert_eq!(m.pending().len(), 1);
    }

    #[tokio::test]
    async fn a_flood_wait_without_a_number_still_waits_at_least_one_second() {
        let dir = TempDir::new("flood2");
        let path = dir.file("f.bin", &[1u8; 100]);
        let mut m = plan_upload("f.bin", &path, 100).unwrap();
        let wire = FakeWire::with_errors(vec![err(ErrorKind::RateLimit, "slow down", None)]);
        let out = drive(&wire, &mut m, ChannelId(1), &path, 100)
            .await
            .unwrap();
        assert_eq!(out.stop.retry_after_secs(), Some(1));
    }

    #[tokio::test]
    async fn permanent_and_auth_are_fatal_and_not_retried_by_the_loop() {
        for (kind, label) in [
            (ErrorKind::Permanent, "permanent"),
            (ErrorKind::Auth, "auth"),
        ] {
            let dir = TempDir::new(&format!("fatal-{label}"));
            let path = dir.file("f.bin", &vec![2u8; 5_000]);
            let mut m = plan_upload("f.bin", &path, 1_000).unwrap();
            let wire = FakeWire::with_errors(vec![err(kind, "nope", None)]);
            let out = drive_to_completion(
                &wire,
                &mut m,
                ChannelId(1),
                &path,
                100,
                5,
                std::time::Duration::from_secs(0),
            )
            .await
            .unwrap();
            assert!(out.stop.is_fatal(), "{label} must be fatal");
            assert_eq!(wire.call_count(), 1, "{label} must not be retried");
        }
    }

    #[tokio::test]
    async fn the_loop_retries_transient_failures_up_to_the_attempt_budget() {
        let dir = TempDir::new("budget");
        let path = dir.file("f.bin", &vec![3u8; 4_000]);
        let mut m = plan_upload("f.bin", &path, 1_000).unwrap();
        let wire = FakeWire::with_errors(vec![
            err(ErrorKind::Transient, "drop 1", None),
            err(ErrorKind::Transient, "drop 2", None),
            err(ErrorKind::Transient, "drop 3", None),
        ]);
        let out = drive_to_completion(
            &wire,
            &mut m,
            ChannelId(1),
            &path,
            100,
            3,
            std::time::Duration::from_secs(0),
        )
        .await
        .unwrap();
        assert!(matches!(out.stop, StopReason::Transient(_)));
        assert_eq!(wire.call_count(), 3, "exactly the attempt budget");
        // Nothing was consumed by any of them.
        assert_eq!(m.pending().len(), 4);
    }

    #[tokio::test]
    async fn a_bounded_batch_stops_with_more_parts_and_resumes() {
        let dir = TempDir::new("batch");
        let path = dir.file("f.bin", &vec![4u8; 50_000]);
        let mut m = plan_upload("f.bin", &path, 10_000).unwrap();
        let wire = FakeWire::new();

        let out = drive(&wire, &mut m, ChannelId(1), &path, 2).await.unwrap();
        assert_eq!(out.stop, StopReason::MoreParts);
        assert_eq!(out.uploaded_now, 2);
        assert!(!out.status.is_complete());

        let out = drive(&wire, &mut m, ChannelId(1), &path, 100)
            .await
            .unwrap();
        assert_eq!(out.stop, StopReason::Complete);
        assert!(out.status.is_complete());
        assert_eq!(wire.call_count(), 5, "no part uploaded twice");
    }

    #[tokio::test]
    async fn the_loop_survives_more_parts_without_sleeping() {
        let dir = TempDir::new("loopbatch");
        let path = dir.file("f.bin", &vec![5u8; 30_000]);
        let mut m = plan_upload("f.bin", &path, 10_000).unwrap();
        let wire = FakeWire::new();
        let out = drive_to_completion(
            &wire,
            &mut m,
            ChannelId(1),
            &path,
            1,
            1,
            std::time::Duration::from_millis(0),
        )
        .await
        .unwrap();
        assert_eq!(out.stop, StopReason::Complete);
        assert!(out.status.is_complete());
        assert_eq!(wire.call_count(), 3);
    }

    #[tokio::test]
    async fn a_file_edited_after_planning_stops_before_uploading_garbage() {
        let dir = TempDir::new("changed");
        let path = dir.file("f.bin", &vec![6u8; 20_000]);
        let mut m = plan_upload("f.bin", &path, 10_000).unwrap();
        // Flip a byte in the second part.
        let mut bytes = std::fs::read(&path).unwrap();
        bytes[15_000] ^= 0xFF;
        std::fs::write(&path, &bytes).unwrap();

        let wire = FakeWire::new();
        let out = drive(&wire, &mut m, ChannelId(1), &path, 100)
            .await
            .unwrap();
        match &out.stop {
            StopReason::SourceChanged(msg) => assert!(msg.contains("changed on disk"), "{msg}"),
            other => panic!("expected SourceChanged, got {other:?}"),
        }
        // The first part (untouched) went. The edited one was rejected by the
        // digest check *before* the wire was called, so no bandwidth was spent
        // uploading bytes we already knew were wrong.
        assert_eq!(out.uploaded_now, 1);
        assert_eq!(
            wire.call_count(),
            1,
            "the changed part must never reach the wire"
        );
        assert!(out.stop.is_fatal());
    }

    #[test]
    fn source_still_matches_detects_a_changed_file() {
        let dir = TempDir::new("match");
        let path = dir.file("f.bin", &vec![7u8; 5_000]);
        let m = plan_upload("f.bin", &path, 2_000).unwrap();
        assert!(source_still_matches(&m, &path).unwrap());

        std::fs::write(&path, vec![7u8; 5_001]).unwrap();
        assert!(!source_still_matches(&m, &path).unwrap(), "size differs");

        let other = dir.file("g.bin", &vec![8u8; 5_000]);
        assert!(
            !source_still_matches(&m, &other).unwrap(),
            "same size, different bytes"
        );
    }

    /// The shape check must be a *shape* check: same size, different bytes passes.
    ///
    /// That is the whole point — `drive` re-hashes each part before sending it, so a
    /// changed byte is caught where it is read, not by re-reading the file on every
    /// batch. This test makes the division of labour explicit so nobody "fixes" the
    /// cheap check into an expensive one again.
    #[test]
    fn the_shape_check_is_cheap_and_a_part_check_is_what_catches_changes() {
        let dir = std::env::temp_dir().join(format!("tgupload-shape-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("shape.bin");
        std::fs::write(&path, vec![5u8; 4096]).unwrap();
        let manifest = plan_upload("shape.bin", &path.to_string_lossy(), 4096).unwrap();
        assert!(source_shape_still_matches(&manifest, &path.to_string_lossy()).unwrap());

        // Same size, one byte different: the shape still matches, so the resume is
        // allowed to continue — and `read_part_verified` is what refuses to send it.
        let mut changed = std::fs::read(&path).unwrap();
        changed[100] = 6;
        std::fs::write(&path, &changed).unwrap();
        assert!(
            source_shape_still_matches(&manifest, &path.to_string_lossy()).unwrap(),
            "a same-size change is invisible to the shape check by design"
        );
        assert!(
            source_still_matches(&manifest, &path.to_string_lossy()).unwrap() == false,
            "the full check does catch it"
        );

        // A different size is refused by the shape check.
        std::fs::write(&path, vec![5u8; 4095]).unwrap();
        assert!(!source_shape_still_matches(&manifest, &path.to_string_lossy()).unwrap());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_manifest_survives_a_round_trip_and_resumes_mid_file() {
        let dir = TempDir::new("resume");
        let path = dir.file("f.bin", &vec![9u8; 40_000]);
        let mut m = plan_upload("f.bin", &path, 10_000).unwrap();
        let wire = FakeWire::new();
        let _ = drive(&wire, &mut m, ChannelId(1), &path, 2).await.unwrap();

        // Persist, reload, and continue in a fresh client.
        let json = manifest_json(&m).unwrap();
        let mut restored = manifest_from_json(&json).unwrap();
        assert_eq!(restored.pending().len(), 2);
        assert_eq!(restored.parts[0].message, Some(1));

        let wire2 = FakeWire::new();
        let out = drive(&wire2, &mut restored, ChannelId(1), &path, 100)
            .await
            .unwrap();
        assert!(out.status.is_complete());
        assert_eq!(wire2.call_count(), 2, "only the two pending parts");
        let call = wire2.calls.lock().unwrap();
        assert_eq!(call[0].0, "f.bin#00002", "resumes at the right index");
    }

    #[tokio::test]
    async fn a_zero_byte_file_uploads_its_single_part_and_completes() {
        let dir = TempDir::new("emptyup");
        let path = dir.file("empty.bin", &[]);
        let mut m = plan_upload("empty.bin", &path, 1024).unwrap();
        let wire = FakeWire::new();
        let out = drive(&wire, &mut m, ChannelId(1), &path, 100)
            .await
            .unwrap();
        assert_eq!(out.stop, StopReason::Complete);
        assert!(out.status.is_complete());
        assert_eq!(out.status.percent(), 100.0);
        assert_eq!(out.status.uploaded_bytes, 0);
        assert_eq!(wire.call_count(), 1);
    }

    #[test]
    fn status_never_reports_more_than_one_hundred_percent() {
        let dir = TempDir::new("pct");
        let path = dir.file("f.bin", &vec![1u8; 3_000]);
        let m = plan_upload("f.bin", &path, 1_000).unwrap();
        let s = status_of(&m);
        assert_eq!(s.percent(), 0.0);
        assert!(!s.is_complete());
        assert!(s.percent() <= 100.0);
    }

    #[test]
    fn explain_never_echoes_anything_but_the_servers_own_message() {
        let e = err(ErrorKind::RateLimit, "FLOOD_WAIT_37", Some(37));
        assert!(explain(&e).contains("37"));
        let e = err(ErrorKind::Auth, "AUTH_KEY_UNREGISTERED", None);
        assert!(explain(&e).contains("sign in again"));
        assert!(!explain(&e).contains("AUTH_KEY_UNREGISTERED"));
    }

    #[tokio::test]
    async fn an_already_complete_upload_makes_no_calls() {
        let dir = TempDir::new("nocalls");
        let path = dir.file("f.bin", &vec![1u8; 2_000]);
        let mut m = plan_upload("f.bin", &path, 1_000).unwrap();
        let wire = FakeWire::new();
        drive(&wire, &mut m, ChannelId(1), &path, 100)
            .await
            .unwrap();
        let before = wire.call_count();
        let out = drive(&wire, &mut m, ChannelId(1), &path, 100)
            .await
            .unwrap();
        assert_eq!(out.stop, StopReason::Complete);
        assert_eq!(wire.call_count(), before, "no duplicate upload");
    }

    #[tokio::test]
    async fn a_reupload_of_a_marked_part_is_rejected_by_the_manifest() {
        // Guards the invariant "mark only once": `mark_uploaded` must refuse a
        // second mark, or a retry bug would overwrite a good message id.
        let dir = TempDir::new("double");
        let path = dir.file("f.bin", &vec![1u8; 1_000]);
        let mut m = plan_upload("f.bin", &path, 1_000).unwrap();
        m.mark_uploaded(0, 42).unwrap();
        assert!(m.mark_uploaded(0, 43).is_err());
        assert_eq!(m.parts[0].message, Some(42));
    }
}
