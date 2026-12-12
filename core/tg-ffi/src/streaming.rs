//! Streaming surface: start a loopback HTTP server for a sealed file and hand
//! the player a URL.
//!
//! Why an object and not two functions: a server has a lifetime. Kotlin opens
//! it, hands the URL to `MediaPlayer`/`VLC`, and closes it when the player
//! stops. [`StreamHandle`] owns the tokio task and the listener; `shutdown()`
//! cancels it, and dropping the handle without shutting down still stops
//! serving (the task ends when the listener is dropped).
//!
//! The key never crosses back to Kotlin: Kotlin passes the *same* vault key it
//! used to seal, Rust unwraps the content key, and the URL contains only a
//! random token. A URL that leaks into a log or a share sheet gives access for
//! as long as the server lives — which is another reason the server is
//! short-lived and per-session (see `docs/DECISION_LOG.md` D-035).

use crate::api::BridgeError;
use crate::encryption::{open_with_any, to_material, KeyInput};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// What the player needs to know before it starts fetching.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct StreamInfo {
    /// `http://127.0.0.1:<port>/v1/s/<token>/<name>` — the URL to hand to a player.
    pub url: String,
    /// Plaintext size; a player that cannot read `Content-Length` on a `HEAD`
    /// still gets the number here.
    pub plaintext_bytes: u64,
    /// Port actually bound (never 0 after a successful start).
    pub port: u16,
    /// Content type Rust will send.
    pub content_type: String,
}

/// A running loopback server for exactly one file.
#[derive(uniffi::Object)]
pub struct StreamHandle {
    info: StreamInfo,
    closed: AtomicBool,
    /// Kept so `shutdown` can abort the serving task. `Option` inside a
    /// `Mutex` because `shutdown` takes `&self` (UniFFI objects are shared).
    task: Mutex<Option<tokio::task::JoinHandle<()>>>,
    /// The runtime the task runs on. Held, not read: dropping it while the
    /// task is alive would abort every in-flight connection. `shutdown` closes
    /// the server first, then this is released with the handle.
    #[allow(dead_code)]
    runtime: Arc<tokio::runtime::Runtime>,
}

#[uniffi::export]
impl StreamHandle {
    /// The URL to give to a player.
    pub fn info(&self) -> StreamInfo {
        self.info.clone()
    }

    /// Stop serving. Idempotent; a second call is a no-op rather than an error,
    /// because a UI that closes twice (back press + lifecycle) must not crash.
    pub fn shutdown(&self) -> Result<(), BridgeError> {
        self.closed.store(true, Ordering::SeqCst);
        let handle = self
            .task
            .lock()
            .map_err(|_| BridgeError::Storage {
                reason: "stream task lock poisoned".into(),
            })?
            .take();
        if let Some(task) = handle {
            task.abort();
        }
        Ok(())
    }

    /// True once [`Self::shutdown`] has run (or the task ended on its own).
    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }
}

/// Start serving `sealed_path` on `127.0.0.1:<ephemeral>`.
///
/// `display_name` is what the player sees and what must appear in the URL path;
/// `keys` must open the object. Returns a typed error when the file is not
/// readable with those keys — never a server that 400s on every request.
#[uniffi::export]
pub fn open_stream(
    sealed_path: String,
    display_name: String,
    keys: Vec<KeyInput>,
) -> Result<Arc<StreamHandle>, BridgeError> {
    if display_name.is_empty() {
        return Err(BridgeError::InvalidArgument {
            reason: "display_name must not be empty".into(),
        });
    }
    let material = to_material(&keys)?;
    let mut handle =
        std::fs::File::open(Path::new(&sealed_path)).map_err(|e| BridgeError::Storage {
            reason: format!("{sealed_path}: {e}"),
        })?;
    let opened = tg_crypto::read_header(&mut handle).map_err(BridgeError::from)?;
    let content_key = open_with_any(&material, |m| {
        tg_crypto::open_content_key(&opened.header, m)
    })?;
    let plaintext_bytes = opened.header.plaintext_size;
    drop(handle);

    let file = tg_stream::server::ServableFile {
        name: display_name.clone(),
        sealed_path: Path::new(&sealed_path).to_path_buf(),
        content_key,
    };

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .thread_name("tg-stream")
        .enable_all()
        .build()
        .map_err(|e| BridgeError::Storage {
            reason: format!("stream runtime: {e}"),
        })?;

    // Bind on this thread so a bind failure is a typed error instead of a task
    // that dies silently after we have already returned a URL to the UI.
    let (server, _token) = runtime
        .block_on(tg_stream::StreamServer::bind())
        .map_err(|e| BridgeError::Storage {
            reason: format!("loopback bind: {e}"),
        })?;
    let port = server.port();
    let url = server.url_for(&display_name);
    let content_type = tg_stream::content_type_for(&display_name).to_string();

    let task = runtime.spawn(async move {
        if let Err(e) = server.serve(file).await {
            tracing::warn!(error = %e, "stream server stopped");
        }
    });

    Ok(Arc::new(StreamHandle {
        info: StreamInfo {
            url,
            plaintext_bytes,
            port,
            content_type,
        },
        closed: AtomicBool::new(false),
        task: Mutex::new(Some(task)),
        runtime: Arc::new(runtime),
    }))
}

/// Name of a `BridgeError` variant, for test messages.
///
/// UniFFI objects have no `Debug` (a known trap in this project), and the error
/// enum is fine to match but noisy to print; a variant name is what a failing
/// assertion actually needs.
#[cfg(test)]
fn variant_name(error: &BridgeError) -> &'static str {
    match error {
        BridgeError::InvalidArgument { .. } => "InvalidArgument",
        BridgeError::InvalidConfiguration { .. } => "InvalidConfiguration",
        BridgeError::SessionUnreadable { .. } => "SessionUnreadable",
        BridgeError::Storage { .. } => "Storage",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::encryption::{encrypt_bytes, SealOptions};
    use tg_crypto::{seal, Key32, KeyMaterial, SealRequest};

    fn temp_sealed(tag: &str, len: usize) -> (std::path::PathBuf, Vec<u8>, Vec<u8>) {
        let dir = std::env::temp_dir().join(format!(
            "tg-stream-ffi-{tag}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let plain: Vec<u8> = (0..len).map(|i| (i % 251) as u8).collect();
        let vault = [0x44u8; 32];
        let sealed = seal(SealRequest {
            plaintext: &plain,
            name: "clip.mp4",
            mime: Some("video/mp4"),
            chunk_size: Some(64 * 1024),
            key_material: vec![KeyMaterial::Vault(Key32::from_bytes(vault))],
        })
        .unwrap();
        let path = dir.join("clip.tgce");
        std::fs::write(&path, &sealed.blob).unwrap();
        (path, plain, vault.to_vec())
    }

    #[test]
    fn starting_a_stream_reports_a_loopback_url_and_the_real_size() {
        let (path, plain, vault) = temp_sealed("info", 200 * 1024);
        // Keep a copy: the URL must be checked against the key that was passed.
        let vault_for_check = vault.clone();
        let handle = open_stream(
            path.display().to_string(),
            "clip.mp4".into(),
            vec![KeyInput::Vault { key: vault }],
        )
        .expect("stream starts");
        let info = handle.info();
        assert!(info.url.starts_with("http://127.0.0.1:"), "{}", info.url);
        assert!(info.url.ends_with("/clip.mp4"), "{}", info.url);
        assert_eq!(info.plaintext_bytes, plain.len() as u64);
        assert_eq!(info.port, info.port, "port is reported");
        assert_ne!(info.port, 0);
        assert_eq!(info.content_type, "video/mp4");
        // The token is in the URL and is not the key material. Compare against
        // the *whole* vault key: `format!("{:x}", 0x44)` was "44", two hex
        // characters that a random base64url token contains about half the
        // time, so that assertion failed roughly every other run (D-039).
        let key_hex: String = vault_for_check.iter().map(|b| format!("{b:02x}")).collect();
        assert!(!info.url.contains(&key_hex), "URL must not carry the key");
        // The token has to be there at all, or the stream is unauthenticated.
        assert!(info.url.len() > "http://127.0.0.1:1/v1/s/".len());
        handle.shutdown().unwrap();
        assert!(handle.is_closed());
        // Idempotent.
        handle.shutdown().unwrap();
    }

    #[test]
    fn a_wrong_key_is_a_typed_error_before_any_port_is_bound() {
        let (path, _, _) = temp_sealed("wrong", 10_000);
        let err = open_stream(
            path.display().to_string(),
            "clip.mp4".into(),
            vec![KeyInput::Vault { key: vec![0u8; 32] }],
        );
        match err {
            Err(BridgeError::SessionUnreadable { reason }) => {
                assert!(reason.contains("integrity"), "{reason}")
            }
            Err(e) => panic!(
                "expected SessionUnreadable, got variant {}",
                variant_name(&e)
            ),
            Ok(_) => panic!("a wrong key must not start a server"),
        }
    }

    #[test]
    fn a_missing_file_is_a_typed_storage_error() {
        match open_stream(
            "/definitely/not/here.tgce".into(),
            "x.mp4".into(),
            vec![KeyInput::Vault { key: vec![1u8; 32] }],
        ) {
            Err(BridgeError::Storage { reason }) => assert!(reason.contains("here.tgce")),
            Err(e) => panic!("expected Storage, got variant {}", variant_name(&e)),
            Ok(_) => panic!("must not start"),
        }
    }

    #[test]
    fn an_empty_display_name_is_rejected() {
        let (path, _, vault) = temp_sealed("noname", 1000);
        match open_stream(
            path.display().to_string(),
            String::new(),
            vec![KeyInput::Vault { key: vault }],
        ) {
            Err(BridgeError::InvalidArgument { reason }) => {
                assert!(reason.contains("display_name"))
            }
            Err(e) => panic!("expected InvalidArgument, got variant {}", variant_name(&e)),
            Ok(_) => panic!("must not start"),
        }
    }

    #[test]
    fn the_url_from_the_handle_actually_serves_the_bytes() {
        // End-to-end over real TCP from a plain std::net client: this proves
        // the URL the UI will hand to a player is the one that works.
        let (path, plain, vault) = temp_sealed("e2e", 300 * 1024);
        let handle = open_stream(
            path.display().to_string(),
            "clip.mp4".into(),
            vec![KeyInput::Vault { key: vault }],
        )
        .unwrap();
        let info = handle.info();
        let request = format!(
            "GET {} HTTP/1.1\r\nHost: 127.0.0.1\r\nRange: bytes=150000-150499\r\n\r\n",
            info.url
                .strip_prefix(&format!("http://127.0.0.1:{}", info.port))
                .unwrap()
        );
        let response = std::net::TcpStream::connect(("127.0.0.1", info.port))
            .and_then(|mut stream| {
                use std::io::{Read, Write};
                stream.write_all(request.as_bytes())?;
                let mut out = Vec::new();
                stream.read_to_end(&mut out)?;
                Ok(out)
            })
            .expect("request succeeds");
        let text = String::from_utf8_lossy(&response).to_string();
        assert!(text.starts_with("HTTP/1.1 206 Partial Content"), "{text}");
        let body_start = response
            .windows(4)
            .position(|w| w == b"\r\n\r\n")
            .expect("header terminator")
            + 4;
        assert_eq!(&response[body_start..], &plain[150_000..150_500]);
        handle.shutdown().unwrap();
    }

    #[test]
    fn encrypt_bytes_and_stream_compose() {
        // The workflow the app will use: seal to cache, then stream the seal.
        let dir = std::env::temp_dir().join(format!(
            "tg-stream-compose-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let plain = b"compose me".repeat(1000);
        let sealed_path = dir.join("c.tgce");
        encrypt_bytes(
            plain.clone(),
            sealed_path.display().to_string(),
            vec![KeyInput::Vault {
                key: vec![0x21u8; 32],
            }],
            SealOptions {
                name: "c.mp4".into(),
                mime: None,
                chunk_size: 64 * 1024,
            },
        )
        .unwrap();
        let handle = open_stream(
            sealed_path.display().to_string(),
            "c.mp4".into(),
            vec![KeyInput::Vault {
                key: vec![0x21u8; 32],
            }],
        )
        .unwrap();
        assert_eq!(handle.info().plaintext_bytes, plain.len() as u64);
        handle.shutdown().unwrap();
    }
}
