//! Loopback HTTP server that serves a sealed file as a seekable stream.
//!
//! The shape of the problem: a media player (or a browser download) speaks
//! HTTP `Range`, but the bytes are TGCE records inside a Telegram part. This
//! crate bridges the two:
//!
//! ```text
//! player ── Range: bytes=1000000-1000999 ──▶ loopback server
//!                                             │  tg-crypto::seek
//!                                             ▼
//!                            2 records (≈128 KiB) decrypted
//!                                             │
//!                                             ▼
//!                          206 Partial Content + Content-Range
//! ```
//!
//! Security boundary: the server binds to `127.0.0.1` only and every path
//! carries a random per-session token. Another app on the device that does not
//! know the token gets `404`, not a file listing.

#![forbid(unsafe_code)]

pub mod http;
pub mod range;
pub mod server;
pub mod token;

pub use http::{Action, Method, Request, RequestError};
pub use range::{ByteRange, RangeOutcome};
pub use server::{serve_file_once, StreamServer};
pub use token::SessionToken;

/// Crate name marker for diagnostics.
pub const CRATE_NAME: &str = "tg-stream";

/// Content type guessed from a file extension.
///
/// Deliberately tiny and conservative: a wrong `Content-Type` on a loopback
/// stream is harmless (players sniff), whereas shipping a MIME database costs
/// size. Unknown extensions are `application/octet-stream`, which is honest.
pub fn content_type_for(name: &str) -> &'static str {
    let ext = name
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "mp4" | "m4v" => "video/mp4",
        "mkv" => "video/x-matroska",
        "webm" => "video/webm",
        "avi" => "video/x-msvideo",
        "mov" => "video/quicktime",
        "mp3" => "audio/mpeg",
        "m4a" => "audio/mp4",
        "flac" => "audio/flac",
        "ogg" | "opus" => "audio/ogg",
        "wav" => "audio/wav",
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "pdf" => "application/pdf",
        "txt" => "text/plain; charset=utf-8",
        "zip" => "application/zip",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn media_extensions_map_to_types_players_accept() {
        assert_eq!(content_type_for("Movie.MP4"), "video/mp4");
        assert_eq!(content_type_for("a.mkv"), "video/x-matroska");
        assert_eq!(content_type_for("no-extension"), "application/octet-stream");
        assert_eq!(
            content_type_for("archive.tar.gz"),
            "application/octet-stream"
        );
    }
}
