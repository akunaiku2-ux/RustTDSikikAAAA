//! Telegram client abstraction (MTProto).
//!
//! [`TgClient`] is the trait boundary between transfer logic and the wire.
//! Production implementations (grammers / TDLib) are selected by the F2
//! spike (see docs/DECISION_LOG.md). Tests use a fake implementation that
//! injects FLOOD_WAIT, timeouts, and DC migration.
//!
//! F3 status: trait + error classification, sealed session persistence
//! (`seal`, `snapshot`, `session_store`), the grammers `Session` bridge
//! (`session_bridge::DbSession`) and invocation error classification
//! (`invocation`), composed end-to-end by `vault`. The live `TgClient`
//! over `SenderPool` lands next.

#![forbid(unsafe_code)]

pub mod invocation;
pub mod live;
pub mod login;
pub mod seal;
pub mod session_bridge;
pub mod session_store;
pub mod snapshot;
pub mod vault;

pub use crate::ErrorKind as TelegramErrorKind;
/// The pinned `grammers-client` this crate is built against.
///
/// Re-exported so downstream crates (the bridge) use the *same* copy and
/// cannot accidentally compile against a different version.
pub use grammers_client as grammers;
pub use invocation::{
    classify_rpc, classify_transport, is_retryable, RpcFailure, TransportFailure,
};
pub use live::{
    batch, plan_range, validate_part, GrammersClient, PostTarget, RangePlan, RemoteDocument,
};
pub use login::{
    login_error_kind, normalize_code, validate_password, validate_phone, LoginFailure, LoginNext,
    LoginSession,
};
pub use seal::{open_frame, seal_frame, session_aad, SealKey};
pub use session_bridge::DbSession;
pub use session_store::{SealedSession, SessionLookup, SessionStore};
pub use snapshot::SessionSnapshot;
pub use vault::{unix_now_ms, SessionVault};

use serde::{Deserialize, Serialize};
use tg_core_types::{ChannelId, MessageId};

/// Classification of Telegram errors for retry policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ErrorKind {
    /// Safe to retry (transient).
    Transient,
    /// Rate limit: honor the wait, never retry immediately.
    RateLimit,
    /// Permanent: do not retry; disable/flag the resource.
    Permanent,
    /// Auth/session problem: re-login or re-auth required.
    Auth,
}

/// Typed Telegram error.
#[derive(Debug, Clone, thiserror::Error)]
#[error("telegram: {kind:?}: {message}")]
pub struct TgError {
    pub kind: ErrorKind,
    pub message: String,
    /// FLOOD_WAIT_X / SLOWMODE_WAIT_X seconds, if applicable.
    pub retry_after_secs: Option<u64>,
}

impl TgError {
    pub fn transient(msg: impl Into<String>) -> Self {
        Self {
            kind: ErrorKind::Transient,
            message: msg.into(),
            retry_after_secs: None,
        }
    }
    pub fn rate_limit(msg: impl Into<String>, after_secs: u64) -> Self {
        Self {
            kind: ErrorKind::RateLimit,
            message: msg.into(),
            retry_after_secs: Some(after_secs),
        }
    }
    pub fn permanent(msg: impl Into<String>) -> Self {
        Self {
            kind: ErrorKind::Permanent,
            message: msg.into(),
            retry_after_secs: None,
        }
    }
    pub fn auth(msg: impl Into<String>) -> Self {
        Self {
            kind: ErrorKind::Auth,
            message: msg.into(),
            retry_after_secs: None,
        }
    }
    pub fn invalid_argument(msg: impl Into<String>) -> Self {
        Self {
            kind: ErrorKind::Permanent,
            message: msg.into(),
            retry_after_secs: None,
        }
    }

    /// Build from a grammers `InvocationError` via the tested classifier.
    pub fn from_invocation(err: &grammers_client::InvocationError) -> Self {
        let classified = crate::invocation::invocation_error_like(err);
        Self {
            kind: classified.kind,
            message: classified.message,
            retry_after_secs: classified.retry_after_secs,
        }
    }

    /// Build from an I/O error raised while streaming to/from Telegram.
    pub fn from_io(err: &std::io::Error) -> Self {
        let classified = crate::invocation::classify_io(err.kind());
        Self {
            kind: classified.kind,
            message: classified.message,
            retry_after_secs: classified.retry_after_secs,
        }
    }
}

/// Classify a raw Telegram error string (e.g. "FLOOD_WAIT_42").
/// Returns `(kind, retry_after_secs)`.
pub fn classify_error(raw: &str) -> (ErrorKind, Option<u64>) {
    let upper = raw.to_ascii_uppercase();
    for prefix in ["FLOOD_WAIT_", "SLOWMODE_WAIT_"] {
        if let Some(rest) = upper.strip_prefix(prefix) {
            if let Ok(secs) = rest.parse::<u64>() {
                return (ErrorKind::RateLimit, Some(secs));
            }
        }
    }
    if upper.contains("PEER_FLOOD") || upper.contains("USER_DEACTIVATED") {
        return (ErrorKind::Permanent, None);
    }
    if upper.contains("AUTH_KEY") || upper.contains("SESSION_PASSWORD_NEEDED") {
        return (ErrorKind::Auth, None);
    }
    if upper.contains("CHAT_WRITE_FORBIDDEN") || upper.contains("FILE_PART") {
        return (ErrorKind::Permanent, None);
    }
    if upper.contains("RPC_CALL_FAIL") || upper.contains("TIMEOUT") || upper.contains("CONNECTION")
    {
        return (ErrorKind::Transient, None);
    }
    (ErrorKind::Transient, None)
}

/// Description of one upload unit (a part) handed to the wire client.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PartUpload {
    pub channel: ChannelId,
    pub name: String,
    pub size: u64,
}

/// Input file descriptor for a Telegram document, resolved after upload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentRef {
    pub channel: ChannelId,
    pub message: MessageId,
    pub size: u64,
    pub file_id: Option<String>,
}

/// The MTProto client boundary. The concrete async trait (boxed futures)
/// lands in F3 once the F2 spike chooses grammers vs TDLib; this synchronous
/// description keeps the error model and classification testable today.
pub trait TgClient: Send + Sync {
    /// Upload one part and return the posted message reference.
    fn upload_part(&self, part: &PartUpload, bytes: Vec<u8>) -> Result<DocumentRef, TgError>;

    /// Download a byte range of a document.
    fn download_range(
        &self,
        doc: &DocumentRef,
        offset: u64,
        length: u64,
    ) -> Result<Vec<u8>, TgError>;

    /// Delete messages (batch, max 100 per call).
    fn delete_messages(&self, channel: ChannelId, messages: &[MessageId]) -> Result<(), TgError>;
}

/// Boxed async signature used by the live adapter.
pub type BoxFuture<'a, T> = std::pin::Pin<Box<dyn std::future::Future<Output = T> + Send + 'a>>;

/// The same boundary as [`TgClient`], but async — this is what the live
/// grammers adapter implements (`GrammersClient`) and what transfer code
/// should depend on. [`TgClient`] stays for synchronous fakes and older tests.
pub trait TgClientAsync: Send + Sync {
    fn upload_part<'a>(
        &'a self,
        part: &'a PartUpload,
        bytes: Vec<u8>,
    ) -> BoxFuture<'a, Result<DocumentRef, TgError>>;

    fn download_range<'a>(
        &'a self,
        doc: &'a DocumentRef,
        remote: &'a live::RemoteDocument,
        offset: u64,
        length: u64,
    ) -> BoxFuture<'a, Result<Vec<u8>, TgError>>;

    fn delete_messages<'a>(
        &'a self,
        messages: &'a [MessageId],
    ) -> BoxFuture<'a, Result<usize, TgError>>;
}

/// A fake client for tests: records calls and injects scripted errors.
#[derive(Default)]
pub struct FakeTgClient {
    /// Errors to return, in order, before succeeding.
    pub scripted_errors: std::sync::Mutex<Vec<TgError>>,
    /// Number of successful uploads served.
    pub uploads: std::sync::atomic::AtomicU64,
}

impl FakeTgClient {
    /// Create with a script of errors (FLOOD_WAIT, timeouts...).
    pub fn with_errors(errors: Vec<TgError>) -> Self {
        Self {
            scripted_errors: std::sync::Mutex::new(errors),
            uploads: std::sync::atomic::AtomicU64::new(0),
        }
    }

    fn next_scripted(&self) -> Option<TgError> {
        let mut g = self
            .scripted_errors
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if g.is_empty() {
            None
        } else {
            Some(g.remove(0))
        }
    }
}

impl TgClient for FakeTgClient {
    fn upload_part(&self, part: &PartUpload, _bytes: Vec<u8>) -> Result<DocumentRef, TgError> {
        if let Some(err) = self.next_scripted() {
            return Err(err);
        }
        let n = self
            .uploads
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Ok(DocumentRef {
            channel: part.channel,
            message: MessageId(n as i64 + 1),
            size: part.size,
            file_id: None,
        })
    }

    fn download_range(
        &self,
        doc: &DocumentRef,
        offset: u64,
        length: u64,
    ) -> Result<Vec<u8>, TgError> {
        if let Some(err) = self.next_scripted() {
            return Err(err);
        }
        let len = length.min(doc.size.saturating_sub(offset)) as usize;
        Ok(vec![0u8; len])
    }

    fn delete_messages(&self, _channel: ChannelId, _messages: &[MessageId]) -> Result<(), TgError> {
        if let Some(err) = self.next_scripted() {
            return Err(err);
        }
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_flood_wait() {
        let (k, s) = classify_error("FLOOD_WAIT_42");
        assert_eq!(k, ErrorKind::RateLimit);
        assert_eq!(s, Some(42));
    }

    #[test]
    fn classifies_permanent() {
        let (k, _) = classify_error("PEER_FLOOD");
        assert_eq!(k, ErrorKind::Permanent);
    }

    #[test]
    fn fake_client_injects_then_succeeds() {
        let fake = FakeTgClient::with_errors(vec![TgError::rate_limit("FLOOD_WAIT_30", 30)]);
        let part = PartUpload {
            channel: ChannelId(1),
            name: "p".into(),
            size: 10,
        };
        assert!(fake.upload_part(&part, vec![0; 10]).is_err());
        let ok = fake
            .upload_part(&part, vec![0; 10])
            .expect("second upload succeeds");
        assert_eq!(ok.size, 10);
    }

    #[test]
    fn fake_download_clamps_to_size() {
        let fake = FakeTgClient::default();
        let doc = DocumentRef {
            channel: ChannelId(1),
            message: MessageId(1),
            size: 5,
            file_id: None,
        };
        assert_eq!(fake.download_range(&doc, 2, 100).unwrap().len(), 3);
    }
}
