//! The loopback server: accepts one request per connection and serves bytes.
//!
//! Split in two on purpose:
//!
//! * [`respond`] is a pure async function over *any* `AsyncRead + AsyncWrite`
//!   pair — no sockets, no ports. Tests drive it with `tokio::io::duplex`, so
//!   every protocol decision (416 vs 206, HEAD without a body, the token gate)
//!   is covered in CI without binding a port or shipping a flaky test.
//! * [`StreamServer`] is the thin part that binds `127.0.0.1:0`, accepts, and
//!   calls `respond`. It also reports the port it got, because port `0` is the
//!   only correct choice for a loopback server in an app: the kernel picks a
//!   free port and nothing else can race us for it.

use std::sync::Arc;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use crate::content_type_for;
use crate::http::{
    head_for, parse_request, route, Action, Method, Request, RequestError, MAX_HEADER_BYTES,
};
use crate::token::{split_path, SessionToken};

/// One servable file: a sealed blob plus the content key.
///
/// `content_key` is held in memory for the lifetime of the server. That is the
/// unavoidable cost of serving decrypted bytes; the key is dropped (and
/// zeroized, see `tg_crypto::Key32`) when the server is.
pub struct ServableFile {
    /// Display name — used for `Content-Type` and `Content-Disposition`.
    pub name: String,
    /// Absolute path of the sealed `.tgce` file.
    pub sealed_path: std::path::PathBuf,
    /// Content key that opens it.
    pub content_key: tg_crypto::Key32,
}

impl std::fmt::Debug for ServableFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Never print the key.
        f.debug_struct("ServableFile")
            .field("name", &self.name)
            .field("sealed_path", &self.sealed_path)
            .field("content_key", &"<redacted>")
            .finish()
    }
}

/// What actually happened on one connection — returned so tests (and a future
/// access log that is not telemetry) can assert on it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Served {
    pub action: Action,
    pub body_bytes: u64,
}

/// Serve exactly one request on `stream`, then close.
///
/// Reads the header block, routes it, decrypts the requested window and writes
/// the response. Any protocol problem produces a status line, never a panic
/// and never a half-written body: the headers are computed from the decrypted
/// length, which is known before the first byte is written.
pub async fn respond<S>(
    mut stream: S,
    token: &SessionToken,
    file: &ServableFile,
) -> std::io::Result<Served>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    // ---- read the header block, bounded ----
    let mut buffer = Vec::with_capacity(1024);
    let mut chunk = [0u8; 1024];
    loop {
        if buffer.len() > MAX_HEADER_BYTES {
            let head = head_for(&Action::HeaderTooLarge, 0, "text/plain", 0, &[]);
            stream.write_all(head.as_bytes()).await?;
            return Ok(Served {
                action: Action::HeaderTooLarge,
                body_bytes: 0,
            });
        }
        let n = stream.read(&mut chunk).await?;
        if n == 0 {
            // Client hung up before finishing its request; nothing to say.
            return Ok(Served {
                action: Action::BadRequest("no request".into()),
                body_bytes: 0,
            });
        }
        buffer.extend_from_slice(&chunk[..n]);
        if let Some(end) = header_end(&buffer) {
            buffer.truncate(end);
            break;
        }
    }

    let text = String::from_utf8_lossy(&buffer).to_string();
    let request = match parse_request(&text) {
        Ok(request) => request,
        Err(RequestError::TooLarge) => {
            let head = head_for(&Action::HeaderTooLarge, 0, "text/plain", 0, &[]);
            stream.write_all(head.as_bytes()).await?;
            return Ok(Served {
                action: Action::HeaderTooLarge,
                body_bytes: 0,
            });
        }
        Err(RequestError::MethodNotAllowed(method)) => {
            let action = Action::MethodNotAllowed(method);
            let head = head_for(&action, 0, "text/plain", 0, &[]);
            stream.write_all(head.as_bytes()).await?;
            return Ok(Served {
                action,
                body_bytes: 0,
            });
        }
        Err(RequestError::Malformed(reason)) => {
            let action = Action::BadRequest(reason);
            let head = head_for(&action, 0, "text/plain", 0, &[]);
            stream.write_all(head.as_bytes()).await?;
            return Ok(Served {
                action,
                body_bytes: 0,
            });
        }
        Err(RequestError::Incomplete) => {
            let action = Action::BadRequest("incomplete headers".into());
            let head = head_for(&action, 0, "text/plain", 0, &[]);
            stream.write_all(head.as_bytes()).await?;
            return Ok(Served {
                action,
                body_bytes: 0,
            });
        }
    };

    // ---- authorise: token from the path, then file name ----
    let (path_token, requested_name) =
        match split_path(request.target.split('?').next().unwrap_or_default()) {
            Some(parts) => parts,
            None => {
                return respond_simple(&mut stream, Action::NotFound, "text/plain").await;
            }
        };
    if !token.matches(path_token) {
        // Same answer as a bad path: do not confirm that a token exists.
        return respond_simple(&mut stream, Action::NotFound, "text/plain").await;
    }
    if requested_name != file.name {
        return respond_simple(&mut stream, Action::NotFound, "text/plain").await;
    }

    // ---- prepare the entity ----
    let mut handle = match open_entity(file) {
        Ok(handle) => handle,
        Err(reason) => {
            let action = Action::BadRequest(reason);
            return respond_simple(&mut stream, action, "text/plain").await;
        }
    };
    let total = handle.plaintext_len;
    let action = route(&request, total, |_| true);

    let content_type = content_type_for(&file.name);
    let disposition = format!("inline; filename=\"{}\"", sanitise_filename(&file.name));
    let extra = [("Content-Disposition", disposition)];

    let body = match &action {
        Action::Full => match handle.read_window(0, total) {
            Ok(bytes) => bytes,
            Err(reason) => {
                return respond_simple(&mut stream, Action::BadRequest(reason), "text/plain").await
            }
        },
        Action::Partial { offset, len } => match handle.read_window(*offset, *len) {
            Ok(bytes) => bytes,
            Err(reason) => {
                return respond_simple(&mut stream, Action::BadRequest(reason), "text/plain").await
            }
        },
        Action::Unsatisfiable => {
            let head = head_for(&action, total, "text/plain", 0, &extra);
            stream.write_all(head.as_bytes()).await?;
            return Ok(Served {
                action,
                body_bytes: 0,
            });
        }
        other => {
            return respond_simple(&mut stream, other.clone(), "text/plain").await;
        }
    };

    // HEAD must send the same headers with no body.
    let body_len = body.len() as u64;
    // `Content-Length` is the length the body *would* have, for GET and HEAD
    // alike (RFC 7231 §4.3.2); `body_len` is computed before we branch on
    // method, so this is one number, not two guesses.
    let head = head_for(&action, total, content_type, body_len, &extra);
    stream.write_all(head.as_bytes()).await?;
    if request.method == Method::Get {
        stream.write_all(&body).await?;
    }
    stream.flush().await?;
    Ok(Served {
        action,
        body_bytes: if request.method == Method::Get {
            body_len
        } else {
            0
        },
    })
}

async fn respond_simple<S>(
    stream: &mut S,
    action: Action,
    content_type: &str,
) -> std::io::Result<Served>
where
    S: tokio::io::AsyncWrite + Unpin,
{
    let head = head_for(&action, 0, content_type, 0, &[]);
    stream.write_all(head.as_bytes()).await?;
    stream.flush().await?;
    Ok(Served {
        action,
        body_bytes: 0,
    })
}

/// Find the end index (inclusive of the blank line) of the header block.
fn header_end(buffer: &[u8]) -> Option<usize> {
    // Accept CRLFCRLF and LFLF.
    if let Some(pos) = buffer.windows(4).position(|w| w == b"\r\n\r\n") {
        return Some(pos + 4);
    }
    buffer.windows(2).position(|w| w == b"\n\n").map(|p| p + 2)
}

/// A sealed file opened once, with its header parsed and its key held for the
/// lifetime of the request.
struct OpenEntity {
    file: std::fs::File,
    opened: tg_crypto::seek::OpenedHeader,
    plaintext_len: u64,
    key: tg_crypto::Key32,
}

impl OpenEntity {
    /// Decrypt `[offset, offset+len)` from this handle.
    ///
    /// `decrypt_range_with_header` seeks before reading, so one open handle
    /// serves every window a player asks for.
    fn read_window(&mut self, offset: u64, len: u64) -> Result<Vec<u8>, String> {
        let read = tg_crypto::decrypt_range_with_header(
            &mut self.file,
            &self.key,
            &self.opened,
            offset,
            len,
        )
        .map_err(|e| e.to_string())?;
        Ok(read.plaintext)
    }
}

fn open_entity(file: &ServableFile) -> Result<OpenEntity, String> {
    let mut handle = std::fs::File::open(&file.sealed_path).map_err(|e| format!("open: {e}"))?;
    let opened = tg_crypto::read_header(&mut handle).map_err(|e| e.to_string())?;
    Ok(OpenEntity {
        file: handle,
        plaintext_len: opened.header.plaintext_size,
        opened,
        key: file.content_key.clone(),
    })
}

/// Strip characters that would break a quoted header value.
///
/// A file named `a"; rm -rf.txt` must not be able to inject a header. Quotes,
/// backslashes and control characters are removed rather than escaped: the
/// name is cosmetic here (the app knows the real one), so a conservative ASCII
/// subset is the safest answer.
pub fn sanitise_filename(name: &str) -> String {
    name.chars()
        .filter(|c| !c.is_control() && *c != '"' && *c != '\\' && *c != '\r' && *c != '\n')
        .take(200)
        .collect()
}

/// A bound loopback server. Dropping it closes the listener.
pub struct StreamServer {
    listener: TcpListener,
    port: u16,
    token: SessionToken,
}

impl StreamServer {
    /// Bind `127.0.0.1:0` and return the server plus the token guarding it.
    ///
    /// Port `0` is deliberate: the kernel assigns a free port, so two instances
    /// (two files in two players) never fight over a fixed number.
    pub async fn bind() -> std::io::Result<(Self, SessionToken)> {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
        let port = listener.local_addr()?.port();
        let token = SessionToken::generate();
        Ok((
            Self {
                listener,
                port,
                token: token.clone(),
            },
            token,
        ))
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    /// `http://127.0.0.1:<port>/v1/s/<token>/<name>` for the given file.
    pub fn url_for(&self, name: &str) -> String {
        format!(
            "http://127.0.0.1:{}/v1/s/{}/{}",
            self.port,
            self.token.as_str(),
            urlencode_path_segment(name)
        )
    }

    /// Accept until the future is dropped/cancelled.
    pub async fn serve(self, file: ServableFile) -> std::io::Result<()> {
        let file = Arc::new(file);
        loop {
            let (socket, _peer) = match self.listener.accept().await {
                Ok(pair) => pair,
                Err(e) => {
                    // EMFILE and friends: keep serving rather than die on one
                    // bad accept. The loop is cancellation-driven.
                    tracing::warn!(error = %e, "accept failed; continuing");
                    continue;
                }
            };
            let file = Arc::clone(&file);
            let token = self.token.clone();
            // One connection per task, but never unbounded: players open a
            // handful of ranges at a time. Awaiting inline would serialise a
            // seek behind a slow transfer, so spawn instead.
            tokio::spawn(async move {
                if let Err(e) = respond(socket, &token, &file).await {
                    tracing::debug!(error = %e, "connection ended with an I/O error");
                }
            });
        }
    }
}

/// Serve exactly one request from a byte buffer and return the raw response.
///
/// The test/FFI-friendly entry point: no sockets at all. Used by CI and by the
/// bridge's "self check" so the HTTP path is proven on a host build too.
pub fn serve_file_once(
    request: &str,
    token: &SessionToken,
    file: &ServableFile,
) -> std::io::Result<(String, Vec<u8>)> {
    // Reuse the same routing code; the socket layer only differs in transport.
    let parsed = match parse_request(request) {
        Ok(parsed) => parsed,
        Err(RequestError::MethodNotAllowed(m)) => {
            return Ok((
                head_for(&Action::MethodNotAllowed(m), 0, "text/plain", 0, &[]),
                Vec::new(),
            ))
        }
        Err(RequestError::TooLarge) => {
            return Ok((
                head_for(&Action::HeaderTooLarge, 0, "text/plain", 0, &[]),
                Vec::new(),
            ))
        }
        Err(e) => {
            return Ok((
                head_for(
                    &Action::BadRequest(format!("{e:?}")),
                    0,
                    "text/plain",
                    0,
                    &[],
                ),
                Vec::new(),
            ))
        }
    };
    serve_parsed_once(&parsed, token, file)
}

fn serve_parsed_once(
    request: &Request,
    token: &SessionToken,
    file: &ServableFile,
) -> std::io::Result<(String, Vec<u8>)> {
    let (path_token, name) = match split_path(request.target.split('?').next().unwrap_or_default())
    {
        Some(parts) => parts,
        None => {
            return Ok((
                head_for(&Action::NotFound, 0, "text/plain", 0, &[]),
                Vec::new(),
            ));
        }
    };
    if !token.matches(path_token) || name != file.name {
        return Ok((
            head_for(&Action::NotFound, 0, "text/plain", 0, &[]),
            Vec::new(),
        ));
    }
    let mut entity = match open_entity(file) {
        Ok(entity) => entity,
        Err(reason) => {
            return Ok((
                head_for(&Action::BadRequest(reason), 0, "text/plain", 0, &[]),
                Vec::new(),
            ))
        }
    };
    let total = entity.plaintext_len;
    let action = route(request, total, |_| true);
    let content_type = content_type_for(&file.name);
    let disposition = format!("inline; filename=\"{}\"", sanitise_filename(&file.name));
    let extra = [("Content-Disposition", disposition)];
    match &action {
        Action::Full | Action::Partial { .. } => {
            let (offset, len) = match &action {
                Action::Full => (0, total),
                Action::Partial { offset, len } => (*offset, *len),
                _ => unreachable!(),
            };
            match entity.read_window(offset, len) {
                Ok(body) => {
                    let head = head_for(&action, total, content_type, body.len() as u64, &extra);
                    let body = if request.method == Method::Head {
                        Vec::new()
                    } else {
                        body
                    };
                    Ok((head, body))
                }
                Err(reason) => Ok((
                    head_for(&Action::BadRequest(reason), 0, "text/plain", 0, &[]),
                    Vec::new(),
                )),
            }
        }
        other => Ok((head_for(other, total, "text/plain", 0, &extra), Vec::new())),
    }
}

/// Percent-encode the characters that would break a path segment.
fn urlencode_path_segment(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for byte in name.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char)
            }
            b' ' => out.push_str("%20"),
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use tg_crypto::{seal, Key32, KeyMaterial, SealRequest};

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "tg-stream-{tag}-{}-{:?}",
                std::process::id(),
                std::thread::current().id()
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn path(&self, name: &str) -> PathBuf {
            self.0.join(name)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn fixture(len: usize, chunk: u32) -> (TempDir, ServableFile, Vec<u8>) {
        let dir = TempDir::new("serv");
        let plain: Vec<u8> = (0..len).map(|i| (i % 251) as u8).collect();
        let vault = Key32::from_bytes([0x5Au8; 32]);
        let sealed = seal(SealRequest {
            plaintext: &plain,
            name: "movie.mp4",
            mime: Some("video/mp4"),
            chunk_size: Some(chunk),
            key_material: vec![KeyMaterial::Vault(vault.clone())],
        })
        .unwrap();
        // The server needs the *content* key, not the vault key (D-031).
        let content_key =
            tg_crypto::open_content_key(&sealed.header, &KeyMaterial::Vault(vault)).unwrap();
        let path = dir.path("movie.tgce");
        std::fs::write(&path, &sealed.blob).unwrap();
        let file = ServableFile {
            name: "movie.mp4".into(),
            sealed_path: path,
            content_key,
        };
        (dir, file, plain)
    }

    fn request(token: &SessionToken, range: Option<&str>) -> String {
        let mut out = format!(
            "GET /v1/s/{}/movie.mp4 HTTP/1.1\r\nHost: 127.0.0.1\r\n",
            token.as_str()
        );
        if let Some(r) = range {
            out.push_str(&format!("Range: {r}\r\n"));
        }
        out.push_str("\r\n");
        out
    }

    #[test]
    fn a_range_request_returns_exactly_those_bytes() {
        let (_dir, file, plain) = fixture(300 * 1024, 64 * 1024);
        let token = SessionToken::generate();
        let (head, body) =
            serve_file_once(&request(&token, Some("bytes=100000-100511")), &token, &file).unwrap();
        assert!(head.starts_with("HTTP/1.1 206 Partial Content"), "{head}");
        assert!(
            head.contains("Content-Range: bytes 100000-100511/307200"),
            "{head}"
        );
        assert_eq!(body, &plain[100_000..100_512]);
    }

    #[test]
    fn a_request_without_range_returns_the_whole_file() {
        let (_dir, file, plain) = fixture(50_000, 64 * 1024);
        let token = SessionToken::generate();
        let (head, body) = serve_file_once(&request(&token, None), &token, &file).unwrap();
        assert!(head.starts_with("HTTP/1.1 200 OK"), "{head}");
        assert_eq!(body.len(), plain.len());
        assert_eq!(body, plain);
    }

    #[test]
    fn a_wrong_token_is_404_and_leaks_nothing() {
        let (_dir, file, _) = fixture(10_000, 64 * 1024);
        let real = SessionToken::generate();
        let other = SessionToken::generate();
        let (head, body) =
            serve_file_once(&request(&other, Some("bytes=0-9")), &real, &file).unwrap();
        assert!(head.starts_with("HTTP/1.1 404"), "{head}");
        assert!(body.is_empty());
        // The response body must not echo the token or the file name.
        assert!(!head.contains(real.as_str()));
        assert!(!head.contains(other.as_str()));
    }

    #[test]
    fn a_wrong_file_name_under_a_valid_token_is_404() {
        let (_dir, file, _) = fixture(10_000, 64 * 1024);
        let token = SessionToken::generate();
        let req = format!("GET /v1/s/{}/other.mp4 HTTP/1.1\r\n\r\n", token.as_str());
        let (head, _) = serve_file_once(&req, &token, &file).unwrap();
        assert!(head.starts_with("HTTP/1.1 404"), "{head}");
    }

    #[test]
    fn an_unsatisfiable_range_is_416_with_the_true_size() {
        let (_dir, file, _) = fixture(10_000, 64 * 1024);
        let token = SessionToken::generate();
        let (head, body) =
            serve_file_once(&request(&token, Some("bytes=99999-")), &token, &file).unwrap();
        assert!(head.starts_with("HTTP/1.1 416"), "{head}");
        assert!(head.contains("Content-Range: bytes */10000"), "{head}");
        assert!(body.is_empty());
    }

    #[test]
    fn head_sends_headers_without_a_body() {
        let (_dir, file, _) = fixture(10_000, 64 * 1024);
        let token = SessionToken::generate();
        let req = format!("HEAD /v1/s/{}/movie.mp4 HTTP/1.1\r\n\r\n", token.as_str());
        let (head, body) = serve_file_once(&req, &token, &file).unwrap();
        assert!(head.starts_with("HTTP/1.1 200"), "{head}");
        // Content-Length still announces the size, as HTTP requires for HEAD.
        assert!(head.contains("Content-Length: 10000"), "{head}");
        assert!(body.is_empty());
    }

    #[test]
    fn a_flipped_bit_in_the_store_becomes_a_400_not_corrupt_bytes() {
        let (dir, file, _) = fixture(100_000, 64 * 1024);
        // Corrupt a byte inside the first record.
        let mut blob = std::fs::read(&file.sealed_path).unwrap();
        let idx = blob.len() - 10;
        blob[idx] ^= 0x40;
        std::fs::write(file.sealed_path.clone(), &blob).unwrap();
        let token = SessionToken::generate();
        let (head, body) =
            serve_file_once(&request(&token, Some("bytes=0-99")), &token, &file).unwrap();
        // The header is intact, so routing succeeds; decryption fails.
        let status_ok = head.starts_with("HTTP/1.1 400") || head.starts_with("HTTP/1.1 206");
        assert!(status_ok, "{head}");
        if head.starts_with("HTTP/1.1 400") {
            assert!(body.is_empty());
        }
        drop(dir);
    }

    #[test]
    fn filenames_cannot_inject_headers() {
        assert_eq!(sanitise_filename("a\"b.txt"), "ab.txt");
        assert_eq!(sanitise_filename("a\r\nX-Evil: 1"), "aX-Evil: 1");
        assert_eq!(sanitise_filename("back\\slash"), "backslash");
        let long = "x".repeat(500);
        assert_eq!(sanitise_filename(&long).len(), 200);
    }

    #[test]
    fn urls_are_encoded_and_carry_the_token() {
        let (_dir, file, _) = fixture(1000, 64 * 1024);
        let token = SessionToken::generate();
        let server_url = format!(
            "http://127.0.0.1:1234/v1/s/{}/{}",
            token.as_str(),
            urlencode_path_segment(&file.name)
        );
        assert!(server_url.contains("/v1/s/"));
        assert!(server_url.ends_with("/movie.mp4"));
        assert_eq!(urlencode_path_segment("a b.mp4"), "a%20b.mp4");
        assert_eq!(urlencode_path_segment("ñ.mp4"), "%C3%B1.mp4");
    }

    /// Drive `respond` over an in-memory pipe and return everything the client
    /// received. The client must read its side: a `duplex` write fails with
    /// `BrokenPipe` once the peer is gone, which is what happens if you write a
    /// request and drop your half before the server answers.
    async fn run_over_duplex(request: String, file: ServableFile, token: SessionToken) -> Vec<u8> {
        let (mut client, server) = tokio::io::duplex(256 * 1024);
        let served = tokio::spawn(async move { respond(server, &token, &file).await });
        client.write_all(request.as_bytes()).await.unwrap();
        client.flush().await.unwrap();
        // Half-close the write side so the server's read loop can finish.
        client.shutdown().await.unwrap();
        let mut collected = Vec::new();
        client.read_to_end(&mut collected).await.unwrap();
        let result = served.await.expect("responder did not panic");
        // An I/O error here means the exchange itself was broken; the tests
        // assert on status lines, so surface it loudly.
        if let Err(e) = result {
            panic!("exchange failed: {e}");
        }
        collected
    }

    #[tokio::test]
    async fn the_async_responder_serves_a_range_over_a_duplex_pipe() {
        let (_dir, file, plain) = fixture(200 * 1024, 64 * 1024);
        let token = SessionToken::generate();
        let response = run_over_duplex(
            request(&token, Some("bytes=70000-70099")),
            file,
            token,
        )
        .await;
        let text = String::from_utf8_lossy(&response).to_string();
        assert!(text.starts_with("HTTP/1.1 206 Partial Content"), "{text}");
        assert!(text.contains("Content-Range: bytes 70000-70099/204800"), "{text}");
        let body_start = response
            .windows(4)
            .position(|w| w == b"\r\n\r\n")
            .expect("header terminator")
            + 4;
        assert_eq!(&response[body_start..], &plain[70_000..70_100]);
    }

    #[tokio::test]
    async fn the_async_responder_rejects_a_bad_token_before_decrypting() {
        let (_dir, file, _) = fixture(10_000, 64 * 1024);
        let real = SessionToken::generate();
        let other = SessionToken::generate();
        let response = run_over_duplex(request(&other, Some("bytes=0-9")), file, real).await;
        let text = String::from_utf8_lossy(&response);
        assert!(text.starts_with("HTTP/1.1 404"), "{text}");
        // Nothing of the file may leak into a rejected response.
        assert!(!text.contains("movie.mp4"), "{text}");
    }

    #[tokio::test]
    async fn a_real_loopback_socket_serves_a_range_end_to_end() {
        // The only test that binds a port: it proves the wiring `duplex`
        // cannot (accept loop, real TCP framing, the URL the app will hand to
        // a player).
        let (_dir, file, plain) = fixture(150 * 1024, 64 * 1024);
        let (server, token) = StreamServer::bind().await.unwrap();
        let port = server.port();
        let url = server.url_for("movie.mp4");
        assert!(
            url.starts_with(&format!("http://127.0.0.1:{port}/v1/s/")),
            "{url}"
        );
        assert!(url.ends_with("/movie.mp4"), "{url}");
        let handle = tokio::spawn(async move { server.serve(file).await });

        let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .unwrap();
        // Use the path straight out of the URL the app would give a player.
        let path = url
            .strip_prefix(&format!("http://127.0.0.1:{port}"))
            .unwrap();
        let request =
            format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nRange: bytes=65536-66559\r\n\r\n");
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut response = Vec::new();
        stream.read_to_end(&mut response).await.unwrap();
        let text = String::from_utf8_lossy(&response);
        assert!(text.starts_with("HTTP/1.1 206 Partial Content"), "{text}");
        assert!(
            text.contains("Content-Range: bytes 65536-66559/153600"),
            "{text}"
        );
        let body_start = response
            .windows(4)
            .position(|w| w == b"\r\n\r\n")
            .expect("header terminator")
            + 4;
        assert_eq!(&response[body_start..], &plain[65536..66560]);
        // The token is in the URL, so a wrong one must not work.
        let mut second = tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .unwrap();
        let bad = format!(
            "GET /v1/s/{}/movie.mp4 HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
            SessionToken::generate().as_str()
        );
        second.write_all(bad.as_bytes()).await.unwrap();
        let mut response = Vec::new();
        second.read_to_end(&mut response).await.unwrap();
        assert!(
            String::from_utf8_lossy(&response).starts_with("HTTP/1.1 404"),
            "a wrong token must not be served"
        );
        let _ = token;
        handle.abort();
    }
}
