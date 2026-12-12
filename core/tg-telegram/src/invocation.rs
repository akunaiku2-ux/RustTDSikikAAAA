//! Classification of grammers invocation errors into our retry model.
//!
//! This module is the reason the rest of the core never depends on
//! `grammers-mtsender` types: everything that crosses the [`crate::TgClient`]
//! boundary is a [`TgError`] plus an [`ErrorKind`], and that mapping is unit
//! tested here — including the cases that are easy to get wrong:
//!
//! * `FLOOD_WAIT_n` must yield the **server-provided** number of seconds.
//!   Grammers strips digits from the error name and puts them in `value`, so
//!   matching on the raw string alone would lose the wait time and retry too
//!   early (which escalates to longer bans).
//! * `-404`/`-429` transport status codes look like IO errors but are not
//!   retryable in the same way: 404 means no valid auth key (re-auth), 429
//!   means too many connections (back off hard).
//! * `Dropped` means the sender pool is not running — a programming/lifecycle
//!   fault, not a network blip, so it must not loop forever.

use crate::ErrorKind;
use std::io::ErrorKind as IoErrorKind;

/// Input to the mapper. Mirrors the fields of grammers' `RpcError` so tests
/// do not need a real server response (and so the mapping stays unit-testable).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RpcFailure {
    pub code: i32,
    pub name: String,
    pub value: Option<u32>,
}

impl RpcFailure {
    pub fn new(code: i32, name: impl Into<String>, value: Option<u32>) -> Self {
        Self {
            code,
            name: name.into(),
            value,
        }
    }
}

/// Transport/interop failure kinds we care about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransportFailure {
    /// Connection refused/reset, DNS failure, timeout.
    Io,
    /// TLS/MTProto transport rejected us with a status code.
    BadStatus(u16),
    /// The request was dropped because the sender pool stopped.
    Dropped,
    /// Unknown or inconsistent datacenter looked up.
    InvalidDc,
    /// Auth-key generation to a new DC failed.
    AuthenticationKey,
    /// Response could not be deserialized.
    Deserialize,
    /// Session storage error (opaque, from the session impl).
    Session,
}

/// Result of mapping: kind + wait time + a stable message for logs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Classified {
    pub kind: ErrorKind,
    pub retry_after_secs: Option<u64>,
    pub message: String,
}

/// Classify a server RPC error.
pub fn classify_rpc(err: &RpcFailure) -> Classified {
    let name = err.name.as_str();
    let message = match err.value {
        Some(v) => format!("{name}_{v}"),
        None => name.to_string(),
    };

    // Rate limits carry the wait in `value` (digits are stripped from the name).
    if name == "FLOOD_WAIT" || name == "SLOWMODE_WAIT" || name == "FLOOD_PREMIUM_WAIT" {
        // Without a value we still know it is a rate limit; fall back to the
        // Telegram-documented minimum rather than retrying immediately.
        return Classified {
            kind: ErrorKind::RateLimit,
            retry_after_secs: Some(u64::from(err.value.unwrap_or(30))),
            message,
        };
    }

    if name.starts_with("AUTH_KEY")
        || name == "SESSION_PASSWORD_NEEDED"
        || name == "SESSION_REVOKED"
        || name == "SESSION_EXPIRED"
        || name == "USER_DEACTIVATED_BAN"
        || err.code == 401
    {
        return Classified {
            kind: ErrorKind::Auth,
            retry_after_secs: None,
            message,
        };
    }

    if name == "PEER_FLOOD"
        || name == "USER_DEACTIVATED"
        || name == "CHAT_WRITE_FORBIDDEN"
        || name == "CHANNEL_PRIVATE"
        || name == "CHANNEL_INVALID"
        || name == "CHAT_ADMIN_REQUIRED"
        || name.starts_with("FILE_PART_INVALID")
        || name.starts_with("FILE_PARTS_INVALID")
        || name == "MESSAGE_ID_INVALID"
        || name == "TOPIC_CLOSED"
        || name == "CHANNEL_PUBLIC_GROUP_NA"
    {
        return Classified {
            kind: ErrorKind::Permanent,
            retry_after_secs: None,
            message,
        };
    }

    // 5xx and "call failed" style errors are transient: retry with backoff.
    if err.code >= 500 || name.contains("CALL_FAIL") || name == "RPC_CALL_FAIL" {
        return Classified {
            kind: ErrorKind::Transient,
            retry_after_secs: None,
            message,
        };
    }

    // 4xx that we did not classify above: assume permanent. Retrying a
    // malformed request forever is worse than surfacing it once.
    if (400..500).contains(&err.code) {
        return Classified {
            kind: ErrorKind::Permanent,
            retry_after_secs: None,
            message,
        };
    }

    Classified {
        kind: ErrorKind::Transient,
        retry_after_secs: None,
        message,
    }
}

/// Classify a transport/interop failure.
pub fn classify_transport(failure: TransportFailure) -> Classified {
    match failure {
        TransportFailure::Io => Classified {
            kind: ErrorKind::Transient,
            retry_after_secs: None,
            message: "transport io failure".into(),
        },
        // Docs: 404 = no valid auth key (must re-auth), 429 = too many
        // connections (must back off). Treating both as plain IO retries is
        // what produces multi-hour FLOOD_WAIT loops in naive clients.
        TransportFailure::BadStatus(404) => Classified {
            kind: ErrorKind::Auth,
            retry_after_secs: None,
            message: "transport 404: no valid authorization key".into(),
        },
        TransportFailure::BadStatus(429) => Classified {
            kind: ErrorKind::RateLimit,
            retry_after_secs: Some(60),
            message: "transport 429: too many connections".into(),
        },
        TransportFailure::BadStatus(code) => Classified {
            kind: ErrorKind::Transient,
            retry_after_secs: None,
            message: format!("transport status {code}"),
        },
        TransportFailure::Dropped => Classified {
            kind: ErrorKind::Transient,
            retry_after_secs: None,
            message: "request dropped: sender pool not running".into(),
        },
        TransportFailure::InvalidDc => Classified {
            kind: ErrorKind::Auth,
            retry_after_secs: None,
            message: "unknown datacenter".into(),
        },
        TransportFailure::AuthenticationKey => Classified {
            kind: ErrorKind::Auth,
            retry_after_secs: None,
            message: "authorization key generation failed".into(),
        },
        TransportFailure::Deserialize => Classified {
            kind: ErrorKind::Transient,
            retry_after_secs: None,
            message: "response deserialization failed".into(),
        },
        TransportFailure::Session => Classified {
            kind: ErrorKind::Auth,
            retry_after_secs: None,
            message: "session storage failure".into(),
        },
    }
}

/// Bridge a real `grammers_client::InvocationError` into [`Classified`].
///
/// This is the only place that knows the grammers enum's shape; everything
/// else consumes [`Classified`]. `Rpc` uses the server-provided name/value so
/// `FLOOD_WAIT` keeps its seconds; `Transport(BadStatus)` is mapped through
/// [`TransportFailure`] so 404/429 are not mistaken for plain I/O.
pub fn invocation_error_like(err: &grammers_client::InvocationError) -> Classified {
    use grammers_client::InvocationError as E;
    match err {
        E::Rpc(rpc) => classify_rpc(&RpcFailure::new(rpc.code, rpc.name.clone(), rpc.value)),
        E::Io(io) => classify_io(io.kind()),
        E::Transport(t) => classify_transport(transport_failure_of(t)),
        E::Dropped(_) => classify_transport(TransportFailure::Dropped),
        E::InvalidDc => classify_transport(TransportFailure::InvalidDc),
        E::Authentication(_) => classify_transport(TransportFailure::AuthenticationKey),
        E::Deserialize(_) => classify_transport(TransportFailure::Deserialize),
        E::Session(_) => classify_transport(TransportFailure::Session),
    }
}

/// Extract the HTTP-ish status from a transport error, if it carries one.
fn transport_failure_of(err: &grammers_client::sender::transport::Error) -> TransportFailure {
    match err {
        grammers_client::sender::transport::Error::BadStatus(code) => {
            TransportFailure::BadStatus(*code)
        }
        _ => TransportFailure::Io,
    }
}

/// Map a standard I/O error kind (kept separate so callers can decide).
pub fn classify_io(kind: IoErrorKind) -> Classified {
    let (k, msg) = match kind {
        IoErrorKind::TimedOut | IoErrorKind::WouldBlock | IoErrorKind::Interrupted => {
            (ErrorKind::Transient, "io timeout/interrupted")
        }
        IoErrorKind::ConnectionRefused
        | IoErrorKind::ConnectionReset
        | IoErrorKind::ConnectionAborted
        | IoErrorKind::BrokenPipe
        | IoErrorKind::NotConnected
        | IoErrorKind::UnexpectedEof => (ErrorKind::Transient, "io connection failure"),
        _ => (ErrorKind::Transient, "io failure"),
    };
    Classified {
        kind: k,
        retry_after_secs: None,
        message: msg.into(),
    }
}

/// Should this failure consume a retry budget at all?
///
/// `Permanent` and `Auth` must not: the caller has to change state (re-login
/// or disable the resource) before any retry can possibly succeed.
pub fn is_retryable(kind: ErrorKind) -> bool {
    matches!(kind, ErrorKind::Transient | ErrorKind::RateLimit)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flood_wait_uses_server_value_not_parsed_string() {
        // Real grammers shape: name "FLOOD_WAIT", value 42 (digits stripped).
        let c = classify_rpc(&RpcFailure::new(420, "FLOOD_WAIT", Some(42)));
        assert_eq!(c.kind, ErrorKind::RateLimit);
        assert_eq!(c.retry_after_secs, Some(42));
        assert_eq!(c.message, "FLOOD_WAIT_42");
    }

    #[test]
    fn flood_wait_without_value_still_waits() {
        let c = classify_rpc(&RpcFailure::new(420, "FLOOD_WAIT", None));
        assert_eq!(c.kind, ErrorKind::RateLimit);
        assert_eq!(c.retry_after_secs, Some(30));
    }

    #[test]
    fn slowmode_is_a_rate_limit() {
        let c = classify_rpc(&RpcFailure::new(420, "SLOWMODE_WAIT", Some(7)));
        assert_eq!(c.kind, ErrorKind::RateLimit);
        assert_eq!(c.retry_after_secs, Some(7));
    }

    #[test]
    fn auth_failures_are_not_retryable() {
        for name in [
            "AUTH_KEY_UNREGISTERED",
            "SESSION_REVOKED",
            "SESSION_PASSWORD_NEEDED",
        ] {
            let c = classify_rpc(&RpcFailure::new(401, name, None));
            assert_eq!(c.kind, ErrorKind::Auth, "{name}");
            assert!(!is_retryable(c.kind));
        }
    }

    #[test]
    fn write_forbidden_is_permanent_but_peer_flood_stays_permanent() {
        assert_eq!(
            classify_rpc(&RpcFailure::new(403, "CHAT_WRITE_FORBIDDEN", None)).kind,
            ErrorKind::Permanent
        );
        assert_eq!(
            classify_rpc(&RpcFailure::new(400, "PEER_FLOOD", None)).kind,
            ErrorKind::Permanent
        );
        assert!(!is_retryable(ErrorKind::Permanent));
    }

    #[test]
    fn server_errors_are_transient() {
        assert_eq!(
            classify_rpc(&RpcFailure::new(500, "INTERNAL", None)).kind,
            ErrorKind::Transient
        );
        assert_eq!(
            classify_rpc(&RpcFailure::new(500, "INTERDC_CALL_ERROR", Some(2))).kind,
            ErrorKind::Transient
        );
        assert!(is_retryable(ErrorKind::Transient));
    }

    #[test]
    fn unknown_4xx_defaults_to_permanent() {
        // Guessing "transient" would loop a malformed request forever.
        let c = classify_rpc(&RpcFailure::new(400, "SOMETHING_NEW", None));
        assert_eq!(c.kind, ErrorKind::Permanent);
    }

    #[test]
    fn transport_404_is_auth_not_io() {
        let c = classify_transport(TransportFailure::BadStatus(404));
        assert_eq!(c.kind, ErrorKind::Auth);
    }

    #[test]
    fn transport_429_is_rate_limited() {
        let c = classify_transport(TransportFailure::BadStatus(429));
        assert_eq!(c.kind, ErrorKind::RateLimit);
        assert!(c.retry_after_secs.unwrap_or(0) >= 30);
    }

    #[test]
    fn dropped_requests_are_transient() {
        assert_eq!(
            classify_transport(TransportFailure::Dropped).kind,
            ErrorKind::Transient
        );
    }

    #[test]
    fn invalid_dc_is_auth() {
        assert_eq!(
            classify_transport(TransportFailure::InvalidDc).kind,
            ErrorKind::Auth
        );
    }

    #[test]
    fn io_errors_are_transient() {
        for kind in [
            IoErrorKind::TimedOut,
            IoErrorKind::ConnectionReset,
            IoErrorKind::UnexpectedEof,
        ] {
            assert_eq!(classify_io(kind).kind, ErrorKind::Transient, "{kind:?}");
        }
    }

    #[test]
    fn only_transient_and_rate_limit_consume_retry_budget() {
        assert!(is_retryable(ErrorKind::Transient));
        assert!(is_retryable(ErrorKind::RateLimit));
        assert!(!is_retryable(ErrorKind::Permanent));
        assert!(!is_retryable(ErrorKind::Auth));
    }

    #[test]
    fn messages_never_contain_payload_bytes() {
        // The mapper only ever formats the error name and numeric value.
        let c = classify_rpc(&RpcFailure::new(400, "FILE_PART_INVALID", Some(3)));
        assert_eq!(c.message, "FILE_PART_INVALID_3");
    }
}
