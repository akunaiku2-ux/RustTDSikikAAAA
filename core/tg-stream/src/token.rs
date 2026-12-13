//! Per-session stream tokens.
//!
//! The loopback server listens on `127.0.0.1`, which on Android is reachable by
//! **every** app on the device. Binding to loopback is therefore not enough:
//! without a capability in the URL, any app could enumerate `127.0.0.1:<port>`
//! and read whatever the server exposes.
//!
//! So the token is a capability:
//! * 32 bytes from the OS CSPRNG, base64url (no padding) — URL-safe without
//!   escaping, which matters because players are careless about `%`.
//! * Compared in constant time. Timing is not the real risk here, but a
//!   comparison that *looks* sloppy invites a future someone to "simplify" the
//!   check.
//! * Rotated per app session, never written to disk. A token that outlives the
//!   process is a token an attacker can read out of a backup.

use base64::Engine;
use rand::{Rng, RngCore};

/// Number of random bytes in a token (43 base64url characters after encoding).
pub const TOKEN_BYTES: usize = 32;

/// A capability that gates every served path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionToken(String);

impl SessionToken {
    /// Mint a fresh token.
    pub fn generate() -> Self {
        let mut bytes = [0u8; TOKEN_BYTES];
        rand::rng().fill_bytes(&mut bytes);
        Self(base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes))
    }

    /// Wrap an existing token (tests, and a caller that persisted one — which
    /// the app deliberately does not do).
    pub fn from_string(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// True when `candidate` is this token. Constant-time comparison.
    ///
    /// A length mismatch returns `false` immediately: the token length is a
    /// constant 43 characters that anyone can read from a URL, so it is not
    /// secret and does not justify loop padding tricks.
    pub fn matches(&self, candidate: &str) -> bool {
        let a = self.0.as_bytes();
        let b = candidate.as_bytes();
        if a.len() != b.len() {
            return false;
        }
        let mut acc = 0u8;
        for (x, y) in a.iter().zip(b.iter()) {
            acc |= x ^ y;
        }
        acc == 0
    }

    /// The URL path prefix this token guards: `/v1/s/<token>/`.
    pub fn path_prefix(&self) -> String {
        format!("/v1/s/{}/", self.0)
    }
}

/// Split a request path into `(token, rest)` if it has the expected shape.
///
/// Deliberately structural: a path that does not start with the prefix is not
/// "denied", it does not exist as far as this server is concerned.
pub fn split_path(path: &str) -> Option<(&str, &str)> {
    let rest = path.strip_prefix("/v1/s/")?;
    let (token, rest) = rest.split_once('/')?;
    if token.is_empty() || rest.is_empty() {
        return None;
    }
    Some((token, rest))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_tokens_are_unique_url_safe_and_long() {
        let a = SessionToken::generate();
        let b = SessionToken::generate();
        assert_ne!(a, b);
        assert_eq!(a.as_str().len(), 43, "32 bytes in unpadded base64url");
        assert!(
            a.as_str()
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_'),
            "token must not need escaping in a player"
        );
        assert!(!a.path_prefix().contains('%'));
    }

    #[test]
    fn matching_is_exact_and_rejects_near_misses() {
        let token = SessionToken::from_string("abc123");
        assert!(token.matches("abc123"));
        assert!(!token.matches("abc124"));
        assert!(!token.matches("abc1234"));
        assert!(!token.matches("abc12"));
        assert!(!token.matches(""));
    }

    #[test]
    fn path_splitting_rejects_shapes_that_could_bypass_the_gate() {
        assert_eq!(split_path("/v1/s/tok/file.mp4"), Some(("tok", "file.mp4")));
        // No token, empty token, empty file, traversal attempt.
        assert_eq!(split_path("/v1/s//file.mp4"), None);
        assert_eq!(split_path("/v1/s/tok/"), None);
        assert_eq!(split_path("/v1/s/tok"), None);
        assert_eq!(split_path("/file.mp4"), None);
        assert_eq!(split_path("/v1/x/tok/file.mp4"), None);
        // A path with `..` is still *structurally* valid; the server never maps
        // paths to the filesystem, so there is nothing to traverse.
        assert_eq!(
            split_path("/v1/s/tok/../../etc/passwd"),
            Some(("tok", "../../etc/passwd"))
        );
    }
}
