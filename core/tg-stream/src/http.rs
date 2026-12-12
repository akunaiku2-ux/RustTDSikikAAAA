//! A deliberately small HTTP/1.1 responder for the loopback streaming server.
//!
//! Why hand-rolled instead of `hyper`/`axum`: the whole surface a media player
//! needs is one `GET`/`HEAD` with an optional `Range`. Adding a full HTTP stack
//! to the APK costs hundreds of KiB in the shipped `.so` and brings a large
//! dependency tree that this project would have to audit for a feature we use
//! two percent of. The trade-off is that *we* must get the protocol details
//! right, so the request parser and the response writer are pure functions
//! with tests; the socket layer only moves bytes.
//!
//! Deliberate limits (each one documented, none silent):
//! * HTTP/1.1 only, one request per connection (`Connection: close`).
//! * No chunked transfer-encoding in requests (a `GET` never needs a body).
//! * Request line + headers capped at [`MAX_HEADER_BYTES`]; larger is `431`.
//! * Only `GET` and `HEAD`; anything else is `405` with an `Allow` header.
//! * No keep-alive, no `Expect: 100-continue`, no compression.
//!
//! **Loopback binding is a security boundary.** The caller must bind to
//! `127.0.0.1` and carry a per-session path token; see [`respond`]'s contract
//! for what the handler checks before serving bytes.

/// Longest request line + header block we accept.
pub const MAX_HEADER_BYTES: usize = 8 * 1024;

/// A parsed request line plus the headers we care about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub method: Method,
    /// Path *including* the query string, exactly as sent.
    pub target: String,
    pub range: Option<String>,
    pub user_agent: Option<String>,
}

/// The two methods this server implements.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    Get,
    Head,
}

/// Why a request could not be parsed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RequestError {
    /// Header block too large.
    TooLarge,
    /// No complete header block in the buffer yet (needs more bytes).
    Incomplete,
    /// Malformed request line or headers.
    Malformed(String),
    /// Valid HTTP, but not a method we serve.
    MethodNotAllowed(String),
}

/// Parse a request from a header block (the bytes up to `\r\n\r\n`).
///
/// Accepts a bare `\n` line ending too: some players send `LF` only, and being
/// pedantic there fails a device test for no security benefit.
pub fn parse_request(block: &str) -> Result<Request, RequestError> {
    if block.len() > MAX_HEADER_BYTES {
        return Err(RequestError::TooLarge);
    }
    let mut lines = block.split('\n').map(|line| line.trim_end_matches('\r'));
    let request_line = lines.next().unwrap_or_default();
    let mut parts = request_line.split_whitespace();
    let method = parts
        .next()
        .ok_or_else(|| RequestError::Malformed("empty request line".into()))?;
    let target = parts
        .next()
        .ok_or_else(|| RequestError::Malformed("missing target".into()))?;
    let version = parts
        .next()
        .ok_or_else(|| RequestError::Malformed("missing version".into()))?;
    if !version.starts_with("HTTP/1.") {
        return Err(RequestError::Malformed(format!(
            "unsupported version {version}"
        )));
    }
    if target.is_empty() || !target.starts_with('/') {
        return Err(RequestError::Malformed(format!(
            "target must be an origin-form path, got {target:?}"
        )));
    }
    let method = match method {
        "GET" => Method::Get,
        "HEAD" => Method::Head,
        other => return Err(RequestError::MethodNotAllowed(other.to_string())),
    };

    let mut range = None;
    let mut user_agent = None;
    for line in lines {
        if line.is_empty() {
            continue;
        }
        let Some((name, value)) = line.split_once(':') else {
            return Err(RequestError::Malformed(format!(
                "header without colon: {line:?}"
            )));
        };
        let value = value.trim();
        // Only the first occurrence wins; duplicate Range headers are a
        // smuggling shape we do not need to support.
        match name.trim().to_ascii_lowercase().as_str() {
            "range" if range.is_none() => range = Some(value.to_string()),
            "user-agent" if user_agent.is_none() => user_agent = Some(value.to_string()),
            _ => {}
        }
    }

    Ok(Request {
        method,
        target: target.to_string(),
        range,
        user_agent,
    })
}

/// What the handler decided.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Serve `len` bytes from `offset` with `206`.
    Partial { offset: u64, len: u64 },
    /// Serve the whole entity with `200`.
    Full,
    /// `416` with the real size so a client can recover.
    Unsatisfiable,
    /// `404`.
    NotFound,
    /// `405`, carrying the original method for the `Allow` header.
    MethodNotAllowed(String),
    /// `431`.
    HeaderTooLarge,
    /// `400`.
    BadRequest(String),
}

/// Turn a parsed request into an [`Action`], given the entity size and a
/// predicate for whether the target path is one this session may serve.
///
/// The predicate is the security boundary: the server must only serve paths
/// that carry the current session token, so another app on the device cannot
/// enumerate or read the user's files by guessing ids.
pub fn route(request: &Request, entity_len: u64, allowed: impl Fn(&str) -> bool) -> Action {
    let path = request.target.split('?').next().unwrap_or_default();
    if !allowed(path) {
        return Action::NotFound;
    }
    // The method was validated at parse time, so this is a `GET` or `HEAD`.
    match request
        .range
        .as_deref()
        .map(|value| crate::range::parse_range(value, entity_len))
    {
        None | Some(crate::range::RangeOutcome::None) => Action::Full,
        Some(crate::range::RangeOutcome::Satisfiable(r)) => Action::Partial {
            offset: r.start,
            len: r.len(),
        },
        Some(crate::range::RangeOutcome::Unsatisfiable) => Action::Unsatisfiable,
    }
}

/// Status line and headers for an [`Action`].
///
/// `content_type` is fixed by the caller; `content_length` must be the number
/// of body bytes actually written.
pub fn head_for(
    action: &Action,
    total: u64,
    content_type: &str,
    content_length: u64,
    extra: &[(&str, String)],
) -> String {
    let mut out = String::with_capacity(256);
    match action {
        Action::Partial { offset, len } => {
            let end = offset + len - 1;
            out.push_str("HTTP/1.1 206 Partial Content\r\n");
            out.push_str(&format!("Content-Range: bytes {offset}-{end}/{total}\r\n"));
        }
        Action::Full => {
            out.push_str("HTTP/1.1 200 OK\r\n");
        }
        Action::Unsatisfiable => {
            out.push_str("HTTP/1.1 416 Range Not Satisfiable\r\n");
            out.push_str(&format!("Content-Range: bytes */{total}\r\n"));
        }
        Action::NotFound => out.push_str("HTTP/1.1 404 Not Found\r\n"),
        Action::MethodNotAllowed(_) => {
            out.push_str("HTTP/1.1 405 Method Not Allowed\r\n");
            out.push_str("Allow: GET, HEAD\r\n");
        }
        Action::HeaderTooLarge => out.push_str("HTTP/1.1 431 Request Header Fields Too Large\r\n"),
        Action::BadRequest(_) => out.push_str("HTTP/1.1 400 Bad Request\r\n"),
    }
    out.push_str(&format!("Content-Length: {content_length}\r\n"));
    if !matches!(action, Action::Partial { .. } | Action::Full) || content_length > 0 {
        out.push_str(&format!("Content-Type: {content_type}\r\n"));
    }
    // Range support must be advertised or some players never try to seek.
    out.push_str("Accept-Ranges: bytes\r\n");
    out.push_str("Connection: close\r\n");
    for (name, value) in extra {
        out.push_str(&format!("{name}: {value}\r\n"));
    }
    out.push_str("\r\n");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const GET_ROOT: &str = "GET /v1/s/abc/file.mp4 HTTP/1.1\r\nHost: 127.0.0.1\r\nRange: bytes=0-1023\r\nUser-Agent: VLC/3.0\r\n\r\n";

    fn parsed(block: &str) -> Request {
        parse_request(block).expect("parses")
    }

    #[test]
    fn a_typical_media_player_request_parses() {
        let r = parsed(GET_ROOT);
        assert_eq!(r.method, Method::Get);
        assert_eq!(r.target, "/v1/s/abc/file.mp4");
        assert_eq!(r.range.as_deref(), Some("bytes=0-1023"));
        assert_eq!(r.user_agent.as_deref(), Some("VLC/3.0"));
    }

    #[test]
    fn head_and_lf_only_line_endings_are_accepted() {
        let r = parsed("HEAD /x HTTP/1.0\nRange: bytes=-5\n");
        assert_eq!(r.method, Method::Head);
        assert_eq!(r.range.as_deref(), Some("bytes=-5"));
    }

    #[test]
    fn other_methods_are_rejected_with_the_method_preserved() {
        match parse_request("POST /x HTTP/1.1\r\n\r\n") {
            Err(RequestError::MethodNotAllowed(m)) => assert_eq!(m, "POST"),
            other => panic!("expected MethodNotAllowed, got {other:?}"),
        }
    }

    #[test]
    fn malformed_requests_are_typed_errors() {
        assert!(matches!(
            parse_request("GET\r\n\r\n"),
            Err(RequestError::Malformed(_))
        ));
        assert!(matches!(
            parse_request("GET / HTTP/2.0\r\n\r\n"),
            Err(RequestError::Malformed(_))
        ));
        assert!(matches!(
            parse_request("GET http://evil/x HTTP/1.1\r\n\r\n"),
            Err(RequestError::Malformed(_))
        ));
        assert!(matches!(
            parse_request("GET /x HTTP/1.1\r\nBroken header\r\n\r\n"),
            Err(RequestError::Malformed(_))
        ));
    }

    #[test]
    fn an_oversized_header_block_is_refused_before_parsing() {
        let huge = format!(
            "GET /x HTTP/1.1\r\nX: {}\r\n\r\n",
            "a".repeat(MAX_HEADER_BYTES)
        );
        assert_eq!(parse_request(&huge), Err(RequestError::TooLarge));
    }

    #[test]
    fn duplicate_range_headers_use_the_first() {
        let r = parsed("GET /x HTTP/1.1\r\nRange: bytes=0-1\r\nRange: bytes=5-9\r\n\r\n");
        assert_eq!(r.range.as_deref(), Some("bytes=0-1"));
    }

    #[test]
    fn the_path_token_gate_is_enforced_before_any_range_work() {
        let r = parsed(GET_ROOT);
        let denied = route(&r, 10_000, |_| false);
        assert_eq!(denied, Action::NotFound);
        let allowed = route(&r, 10_000, |path| path.starts_with("/v1/s/abc/"));
        assert_eq!(
            allowed,
            Action::Partial {
                offset: 0,
                len: 1024
            }
        );
    }

    #[test]
    fn a_request_without_range_gets_the_whole_entity() {
        let r = parsed("GET /f HTTP/1.1\r\n\r\n");
        assert_eq!(route(&r, 5000, |_| true), Action::Full);
    }

    #[test]
    fn a_query_string_does_not_break_the_path_match() {
        let r = parsed("GET /f?t=1234 HTTP/1.1\r\nRange: bytes=0-9\r\n\r\n");
        assert_eq!(
            route(&r, 100, |p| p == "/f"),
            Action::Partial { offset: 0, len: 10 }
        );
    }

    #[test]
    fn a_206_response_carries_the_exact_content_range() {
        let head = head_for(
            &Action::Partial {
                offset: 1000,
                len: 500,
            },
            10_000,
            "video/mp4",
            500,
            &[],
        );
        assert!(
            head.starts_with("HTTP/1.1 206 Partial Content\r\n"),
            "{head}"
        );
        assert!(
            head.contains("Content-Range: bytes 1000-1499/10000\r\n"),
            "{head}"
        );
        assert!(head.contains("Content-Length: 500\r\n"));
        assert!(head.contains("Accept-Ranges: bytes\r\n"));
        assert!(head.contains("Content-Type: video/mp4\r\n"));
        assert!(head.ends_with("\r\n\r\n"));
    }

    #[test]
    fn a_416_response_tells_the_client_the_real_size() {
        let head = head_for(&Action::Unsatisfiable, 12_345, "video/mp4", 0, &[]);
        assert!(head.starts_with("HTTP/1.1 416"));
        assert!(head.contains("Content-Range: bytes */12345\r\n"), "{head}");
        assert!(head.contains("Content-Length: 0\r\n"));
    }

    #[test]
    fn a_405_response_advertises_the_allowed_methods() {
        let head = head_for(
            &Action::MethodNotAllowed("POST".into()),
            0,
            "text/plain",
            0,
            &[],
        );
        assert!(head.starts_with("HTTP/1.1 405"));
        assert!(head.contains("Allow: GET, HEAD\r\n"));
    }

    #[test]
    fn extra_headers_are_appended_verbatim() {
        let head = head_for(
            &Action::Full,
            10,
            "video/mp4",
            10,
            &[(
                "Content-Disposition",
                "inline; filename=\"a.mp4\"".to_string(),
            )],
        );
        assert!(head.contains("Content-Disposition: inline; filename=\"a.mp4\"\r\n"));
    }
}
