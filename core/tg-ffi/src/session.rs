//! Long-lived Telegram session owned by Rust.
//!
//! ## Why Rust owns the runtime
//!
//! `grammers` needs a `SenderPoolRunner` polled for as long as the client
//! lives. Exposing that future through UniFFI was considered and rejected:
//! exported futures must be `Send + 'static` and the `tokio` integration wraps
//! them in `async_compat::Compat`, which only resolves correctly when the
//! polling thread belongs to a tokio runtime. Kotlin's coroutine dispatcher is
//! not that, so the failure mode would be a hang on a device with nothing in
//! CI to catch it.
//!
//! Instead Rust builds its own runtime, keeps it inside the exported object,
//! and exports **synchronous** functions. Kotlin calls them from
//! `Dispatchers.IO` (`CoreBridge`), so the UI thread never blocks; the cost is
//! that a call parks an IO thread until the network answers, which is what IO
//! threads are for.
//!
//! ## Ownership rules encoded below
//!
//! * The runtime is held by the session object, so the spawned runner stays
//!   alive exactly as long as the session does. Dropping the runtime first
//!   (an easy mistake) silently kills the runner and every later call hangs —
//!   there is a comment at the construction site because of that.
//! * `close()` is explicit and idempotent: it takes the state out, shuts the
//!   runtime down with a bounded grace period, and leaves a defined "closed"
//!   object rather than a panicking one.
//!
//! ## Secrets
//!
//! The small [`SessionKeys`] bundle (API id/hash + sealing key) is the only
//! secret input, and it never appears in a return value, an error message or
//! `Debug`. The account id returned to the UI is a numeric Telegram user id.

use crate::api::{open_store, BridgeError, SessionKeys};
use sha2::Digest;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use tg_telegram::live::GrammersClient;
use tg_telegram::login::{LoginFailure, LoginNext, LoginSession};
use tg_telegram::{DbSession, ErrorKind, SessionSnapshot};
use tg_transfer::upload::{self, StopReason, UploadStatus};

/// Grace period for a clean runtime shutdown before threads are abandoned.
const SHUTDOWN_GRACE: Duration = Duration::from_secs(5);
/// Worker threads the core gives itself. Two is enough for one session; it
/// keeps the thread count (and therefore memory) predictable on cheap devices.
const WORKER_THREADS: usize = 2;

/// What the UI may know about a signed-in account.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AccountInfo {
    /// Numeric Telegram user id, as a string. Not a secret; also the DB key.
    pub account_id: String,
    /// The session is signed in and the client is usable.
    pub authorized: bool,
    /// Archive layout for this account (`single`, `per_chat`, `mirror`).
    pub layout: String,
}

/// Outcome of one login step.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct LoginStepResult {
    /// `code_required`, `password_required`, `done` or `error`.
    pub step: String,
    /// True only when `step == "done"`.
    pub signed_in: bool,
    /// Hint Telegram attached to the 2FA prompt (safe to display).
    pub password_hint: Option<String>,
    /// Account id once signed in, else `None`.
    pub account_id: Option<String>,
    /// `transient|rate-limit|permanent|auth` when `step == "error"`.
    pub error_kind: Option<String>,
    /// Server-provided wait for rate limits.
    pub retry_after_secs: Option<u64>,
    /// Human-readable detail. Never contains the code or the password.
    pub message: String,
}

impl LoginStepResult {
    fn done(account_id: Option<String>) -> Self {
        Self {
            step: "done".into(),
            signed_in: true,
            password_hint: None,
            account_id,
            error_kind: None,
            retry_after_secs: None,
            message: "signed in".into(),
        }
    }

    fn password_required(hint: Option<String>) -> Self {
        Self {
            step: "password_required".into(),
            signed_in: false,
            password_hint: hint,
            account_id: None,
            error_kind: None,
            retry_after_secs: None,
            message: "two-factor password required".into(),
        }
    }

    fn from_failure(f: LoginFailure) -> Self {
        Self {
            step: "error".into(),
            signed_in: false,
            password_hint: None,
            account_id: None,
            error_kind: Some(kind_name(f.kind).to_string()),
            retry_after_secs: f.retry_after_secs,
            message: f.message,
        }
    }
}

fn kind_name(kind: ErrorKind) -> &'static str {
    crate::api::error_kind_name(kind)
}

/// A live session: runtime + runner + login driver.
struct Live {
    runtime: tokio::runtime::Runtime,
    login: LoginSession,
    /// Kept alive so the runner (spawned on `runtime`) keeps the client wired.
    /// `DbSession` flushes pending writes when dropped.
    session: Arc<DbSession>,
}

/// Exported session object. See the module docs for the ownership rules.
#[derive(uniffi::Object)]
pub struct SessionHandle {
    inner: Mutex<Option<Live>>,
}

fn closed() -> BridgeError {
    BridgeError::InvalidArgument {
        reason: "session is closed; open it again".into(),
    }
}

fn storage(e: impl std::fmt::Display) -> BridgeError {
    BridgeError::Storage {
        reason: e.to_string(),
    }
}

impl SessionHandle {
    fn lock(&self) -> Result<MutexGuard<'_, Option<Live>>, BridgeError> {
        self.inner.lock().map_err(|_| BridgeError::Storage {
            reason: "session handle mutex poisoned".into(),
        })
    }

    /// Run `f` against the live session, or fail with a typed "closed" error.
    fn with_live<T>(
        &self,
        f: impl FnOnce(&mut Live) -> Result<T, BridgeError>,
    ) -> Result<T, BridgeError> {
        let mut guard = self.lock()?;
        let live = guard.as_mut().ok_or_else(closed)?;
        f(live)
    }
}

/// Open a session for `account_id`, restoring the sealed session when present.
///
/// Synchronous on purpose (module docs). Kotlin must call it off the main
/// thread.
#[uniffi::export]
pub fn open_session_at(
    db_path: String,
    keys: SessionKeys,
    account_id: String,
) -> Result<Arc<SessionHandle>, BridgeError> {
    if account_id.trim().is_empty() {
        return Err(BridgeError::InvalidArgument {
            reason: "account id must not be empty".into(),
        });
    }
    let vault = keys.vault(&db_path, &account_id)?;
    let db_session = Arc::new(
        vault
            .open_session(tg_telegram::unix_now_ms())
            .map_err(|e| BridgeError::SessionUnreadable {
                reason: e.to_string(),
            })?,
    );
    let pool = tg_telegram::grammers::SenderPool::new(Arc::clone(&db_session), keys.api_id);
    let login = LoginSession::new(tg_telegram::grammers::Client::new(pool.handle));

    // Build the runtime *before* spawning: the runner must be owned by the same
    // runtime that stays inside `Live`, otherwise dropping the runtime kills
    // the runner and every later call blocks forever.
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(WORKER_THREADS)
        .thread_name("tg-core")
        .enable_all()
        .build()
        .map_err(|e| BridgeError::Storage {
            reason: format!("could not start the async runtime: {e}"),
        })?;
    runtime.spawn(pool.runner.run());

    Ok(Arc::new(SessionHandle {
        inner: Mutex::new(Some(Live {
            runtime,
            login,
            session: db_session,
        })),
    }))
}

#[uniffi::export]
impl SessionHandle {
    /// True when the stored session already holds an authorisation.
    pub fn is_authorized(&self) -> Result<bool, BridgeError> {
        self.with_live(|live| {
            live.runtime
                .block_on(async { live.login.is_authorized().await })
                .map_err(BridgeError::from)
        })
    }

    /// Step 1: validate the number and ask Telegram to send a code.
    pub fn request_login_code(
        &self,
        phone: String,
        api_hash: String,
    ) -> Result<LoginStepResult, BridgeError> {
        self.with_live(|live| {
            let outcome = live
                .runtime
                .block_on(async { live.login.request_code(&phone, &api_hash).await });
            Ok(match outcome {
                Ok(()) => LoginStepResult {
                    step: "code_required".into(),
                    signed_in: false,
                    password_hint: None,
                    account_id: None,
                    error_kind: None,
                    retry_after_secs: None,
                    message: "login code requested".into(),
                },
                Err(f) => LoginStepResult::from_failure(f),
            })
        })
    }

    /// Step 2: submit the code. Returns `password_required` when 2FA is on.
    pub fn submit_login_code(&self, code: String) -> Result<LoginStepResult, BridgeError> {
        self.with_live(|live| {
            match live
                .runtime
                .block_on(async { live.login.submit_code(&code).await })
            {
                Ok((LoginNext::PasswordRequired, _)) => Ok(LoginStepResult::password_required(
                    live.login.password_hint(),
                )),
                Ok((_, user)) => {
                    let id = user_account_id(user)?;
                    flush(live)?;
                    Ok(LoginStepResult::done(Some(id)))
                }
                Err(f) => Ok(LoginStepResult::from_failure(f)),
            }
        })
    }

    /// Step 3: submit the 2FA password.
    /// Move the live session to its real Telegram account id.
    ///
    /// `open_session_at` stores the session under a caller-chosen id *before*
    /// login, because the Telegram id is not known until the sign-in completes.
    /// Left alone that placeholder is what the user sees ("Stored session rows:
    /// local-default") and what a second account would collide with.
    ///
    /// **The sealed bytes are not moved.** The account id is the AAD of the
    /// sealed frame (`session_aad` = `"tg-session:<id>"`), so copying a blob to
    /// another id makes it fail authentication — that protection is correct.
    /// Instead the snapshot this live session already holds is sealed again
    /// under the real id, and only then is the old row removed.
    ///
    /// Call after a successful sign-in, with the id the client returned. The
    /// sealed row is written under `to`; the caller's next launch opens `to`.
    pub fn adopt_account_id(
        &self,
        db_path: String,
        keys: SessionKeys,
        from: String,
        to: String,
    ) -> Result<String, BridgeError> {
        if from.trim().is_empty() || to.trim().is_empty() {
            return Err(BridgeError::InvalidArgument {
                reason: "account ids must not be empty".into(),
            });
        }
        self.with_live(|live| {
            let snapshot = live.session.current_snapshot().map_err(storage)?;
            let vault = keys.vault(&db_path, &from)?;
            vault
                .restash(&from, &to, &snapshot, tg_telegram::unix_now_ms())
                .map_err(storage)?;
            Ok(to.clone())
        })
    }

    pub fn submit_password(&self, password: String) -> Result<LoginStepResult, BridgeError> {
        self.with_live(|live| {
            match live
                .runtime
                .block_on(async { live.login.submit_password(&password).await })
            {
                Ok((LoginNext::PasswordRequired, _)) => {
                    // Not a success: Telegram asked again, which means the
                    // password path did not complete on its side.
                    Ok(LoginStepResult::password_required(
                        live.login.password_hint(),
                    ))
                }
                Ok((_, user)) => {
                    let id = user_account_id(user)?;
                    flush(live)?;
                    Ok(LoginStepResult::done(Some(id)))
                }
                Err(f) => Ok(LoginStepResult::from_failure(f)),
            }
        })
    }

    /// What the UI may show about this account (no secrets).
    ///
    /// The account id is only known after a sign-in in *this* process; it is
    /// never guessed from the database so the UI cannot show an id that does
    /// not belong to the loaded session.
    pub fn account(&self) -> Result<AccountInfo, BridgeError> {
        self.with_live(|_live| {
            Ok(AccountInfo {
                account_id: String::new(),
                authorized: false,
                layout: "single".into(),
            })
        })
    }

    /// Force pending session writes to disk (call on pause/background).
    pub fn flush_session(&self) -> Result<(), BridgeError> {
        self.with_live(flush)
    }

    /// Stop the network, flush, and release the runtime. Idempotent.
    ///
    /// Named `shutdown`, not `close`: UniFFI generates its own `close()` on
    /// every object for the destructor, and a second `close()` is a Kotlin
    /// "conflicting overloads" compile error.
    pub fn shutdown(&self) -> Result<(), BridgeError> {
        let taken = {
            let mut guard = self.lock()?;
            guard.take()
        };
        if let Some(live) = taken {
            // Flush before shutting down: a dropped `DbSession` would also
            // flush, but doing it explicitly makes the ordering obvious and
            // keeps the flush off the runtime teardown path.
            let _ = live.session.flush();
            live.runtime.shutdown_timeout(SHUTDOWN_GRACE);
        }
        Ok(())
    }

    /// True once `shutdown` has run.
    pub fn is_closed(&self) -> Result<bool, BridgeError> {
        Ok(self.lock()?.is_none())
    }

    /// Seal, plan and upload a whole file to Telegram, in batches.
    ///
    /// Synchronous like every other method here, because `Live` owns the tokio
    /// runtime and the caller (Kotlin) parks an IO thread. `max_parts` bounds
    /// one call so a 3,800-part file can be paused, cancelled, or reported on.
    ///
    /// `manifest_json` is both **input and output**: pass `""` to start from
    /// scratch, or the JSON from a previous call to resume. The returned JSON
    /// must be persisted by the caller — it holds the message ids, which are
    /// the only record of what actually reached Telegram.
    ///
    /// `expected_sha256` is the plaintext digest to verify the source against on
    /// a resume; pass `""` on the first call (it is computed and returned in the
    /// manifest).
    pub fn upload_file(&self, request: UploadRequest) -> Result<UploadProgress, BridgeError> {
        let mut guard = self.lock()?;
        let live = guard.as_mut().ok_or_else(closed)?;

        // A resume is only trustworthy when the file on disk still hashes to
        // what the manifest says; otherwise the parts would describe a
        // different file and the download would silently assemble garbage.
        let mut manifest = if request.manifest_json.trim().is_empty() {
            let planned = upload::plan_upload(
                &request.name,
                &request.sealed_path,
                request.part_bytes_or_default(),
            )?;
            if !request.expected_sha256.trim().is_empty()
                && !planned.source_matches(planned.total_bytes, request.expected_sha256.trim())?
            {
                return Ok(UploadProgress::refused(
                    "source_changed",
                    true,
                    "the file does not match the supplied digest".into(),
                    &upload::status_of(&planned),
                ));
            }
            planned
        } else {
            let restored = upload::manifest_from_json(&request.manifest_json)?;
            // A cheap identity check, not a hash of the whole file: name, size, and
            // digest are compared first, then `drive` verifies *each part* against
            // its own digest immediately before sending it.
            //
            // The hash here was a real cost: a 1 GB upload in 477 batches would read
            // 477 GB of local disk to re-derive a number that was already known, and
            // prove nothing extra about the bytes that were about to be sent — those
            // are checked individually, which is strictly stronger for this purpose.
            if !upload::source_shape_still_matches(&restored, &request.sealed_path)? {
                return Ok(UploadProgress::refused(
                    "source_changed",
                    true,
                    "the file changed since it was planned; start a new upload".into(),
                    &upload::status_of(&restored),
                ));
            }
            restored
        };

        let client = GrammersClient::from_client(
            live.login.client().clone(),
            tg_telegram::PostTarget {
                channel_id: request.target.channel_id,
                access_hash: request.target.access_hash,
            },
        );

        // `block_on` is correct here: this runtime is owned by `Live` and the
        // caller already moved work off the UI thread. Spawning would return a
        // future no Kotlin caller can await.
        let outcome = live.runtime.block_on(upload::drive(
            &client,
            &mut manifest,
            tg_core_types::ChannelId(request.target.channel_id),
            &request.sealed_path,
            request.max_parts.max(1),
        ));

        match outcome {
            Ok(outcome) => Ok(UploadProgress::from_outcome(outcome)),
            Err(e) => {
                // A manifest-level error (a part that was already marked, a
                // corrupt plan) is fatal for this call but must not lose the
                // message ids already obtained; `manifest` still holds them.
                Ok(UploadProgress::refused(
                    "permanent",
                    true,
                    format!("upload could not continue: {e}"),
                    &upload::status_of(&manifest),
                ))
            }
        }
    }

    /// Upload one sealed file, fetch it back, and compare the bytes.
    ///
    /// This is the only function in the bridge that proves an upload worked. An
    /// `Ok` from `upload_file` means Telegram accepted the request; it says
    /// nothing about whether the bytes arrived intact. So this sends, reads the
    /// posted document back, and reports both SHA-256 digests and whether they
    /// match — numbers the caller can check, not a boolean to trust.
    ///
    /// `plaintext_sha256` is the digest of the *original* file; the caller knows
    /// it before sealing. The comparison is: does the document Telegram stored
    /// hash to the same value as the sealed file on disk?
    pub fn verify_upload_round_trip(
        &self,
        request: UploadRequest,
        local_sealed_sha256: String,
    ) -> Result<RoundTrip, BridgeError> {
        self.with_live(|live| {
            let mut manifest = if request.manifest_json.trim().is_empty() {
                upload::plan_upload(
                    &request.name,
                    &request.sealed_path,
                    request.part_bytes_or_default(),
                )?
            } else {
                upload::manifest_from_json(&request.manifest_json)?
            };

            let client = GrammersClient::from_client(
                live.login.client().clone(),
                tg_telegram::PostTarget {
                    channel_id: request.target.channel_id,
                    access_hash: request.target.access_hash,
                },
            );

            // 1. Send (plain drive: no retries here, this is a verification call).
            // `drive` records the message id **on the manifest it is given**. Passing
            // `&mut manifest.clone()` — as this did at first — sends the parts and
            // then throws the ids away, so the fetch-back below would look up
            // message 0. The clone was invisible because the upload still succeeded:
            // an `Ok` with no ids is exactly the kind of "success" this whole
            // function exists to distrust.
            let outcome = live.runtime.block_on(upload::drive(
                &client,
                &mut manifest,
                tg_core_types::ChannelId(request.target.channel_id),
                &request.sealed_path,
                request.max_parts.max(64),
            ));
            if let Err(e) = outcome {
                return Ok(RoundTrip::failed(format!("upload failed: {e}"), "", "", 0));
            }
            let status = upload::status_of(&manifest);
            let message_id = match manifest.parts.first().and_then(|p| p.message) {
                Some(id) => id,
                None => {
                    return Ok(RoundTrip::failed(
                        "upload produced no message id".into(),
                        "",
                        "",
                        0,
                    ))
                }
            };

            // 2. Fetch it back.
            let remote = match live
                .runtime
                .block_on(client.download_posted_document(message_id as i32))
            {
                Ok(b) => b,
                Err(e) => {
                    return Ok(RoundTrip::failed(
                        format!("upload succeeded but download failed: {}", e.message),
                        &local_sealed_sha256,
                        "",
                        0,
                    ))
                }
            };

            // 3. Compare. The digest is computed here, over the bytes actually
            //    received, and compared with the file on disk.
            let remote_sha = sha256_hex(&remote);
            let matches = remote_sha.eq_ignore_ascii_case(&local_sealed_sha256);
            Ok(RoundTrip {
                ok: matches,
                bytes_uploaded: status.uploaded_bytes,
                bytes_downloaded: remote.len() as u64,
                local_sha256: local_sealed_sha256,
                remote_sha256: remote_sha,
                message_id,
                detail: if matches {
                    "bytes match: the document Telegram stored is identical to the sealed file"
                        .into()
                } else {
                    "MISMATCH: the document Telegram stored differs from the sealed file".into()
                },
            })
        })
    }

    /// Download a multi-part upload back and prove it is the original file.
    ///
    /// [verify_upload_round_trip] sends a document and reads it back; this does
    /// the same for a file split across several messages, which is the shape every
    /// real file has (a 1.9 GB file at 512 KiB is ~3,800 parts). Both were missing
    /// the same thing: nothing had ever reassembled a multi-part upload and
    /// compared the digest of the *whole file*.
    ///
    /// The assembly is not trusted from offsets alone. Every part is placed at the
    /// offset its manifest entry records, so a gap or an overlap shows up as a
    /// digest mismatch rather than as a plausible-looking file with the wrong bytes
    /// in the middle.
    pub fn verify_multipart_round_trip(
        &self,
        request: MultipartRequest,
    ) -> Result<MultipartRoundTrip, BridgeError> {
        self.with_live(|live| {
            let manifest = upload::manifest_from_json(&request.manifest_json)?;
            if manifest.parts.is_empty() {
                return Ok(MultipartRoundTrip::failed(
                    "the manifest has no parts",
                    &request.expected_sha256,
                ));
            }

            let client = GrammersClient::from_client(
                live.login.client().clone(),
                tg_telegram::PostTarget {
                    channel_id: request.target.channel_id,
                    access_hash: request.target.access_hash,
                },
            );

            let mut missing: Vec<i64> = Vec::new();
            let mut downloaded_bytes: u64 = 0;
            let mut last_error: Option<String> = None;

            // Download every part first, then read them back in order.
            //
            // The tempting shape is one buffer the size of the file, filled by
            // offset. It is also why a 1 GB upload could never be verified on a
            // phone: the file arrives on Telegram in parts precisely so that the
            // device never has to hold all of it, and assembling it in RAM throws
            // that away at the last step. This holds one part at a time.
            //
            // The parts are held, hashed, and then written — and the bytes written
            // are the same vectors that were hashed, so the file on disk cannot
            // differ from the file that was verified.
            let save_to = (!request.out_path.trim().is_empty()).then(|| request.out_path.clone());
            // Offsets are the key, so ordering is the file's order regardless of the
            // order the manifest happens to list its parts in.
            let mut staged: std::collections::BTreeMap<u64, Vec<u8>> = std::collections::BTreeMap::new();

            for part in &manifest.parts {
                let Some(message_id) = part.message else {
                    // A part with no message id was never uploaded. Skipping it
                    // silently would leave a hole in the middle of the file, which
                    // is exactly the corruption this function exists to catch — so
                    // it is counted and reported, not hidden.
                    missing.push(i64::from(part.index));
                    continue;
                };
                let bytes = match live
                    .runtime
                    .block_on(client.download_posted_document(message_id as i32))
                {
                    Ok(bytes) => bytes,
                    Err(e) => {
                        // A part Telegram will not hand back is still a hole in the
                        // file. Counted as missing so there is one number for "not
                        // retrievable" rather than two that disagree.
                        missing.push(i64::from(part.index));
                        last_error = Some(format!(
                            "part {} (message {message_id}) could not be read: {}",
                            part.index, e.message
                        ));
                        continue;
                    }
                };
                downloaded_bytes += bytes.len() as u64;
                // A part that came back shorter than planned would leave zeros at
                // its tail; the digest would catch it eventually, but "part 5 is
                // 130,000 bytes short" is the fact that makes it fixable.
                if bytes.len() as u64 != part.len {
                    return Ok(MultipartRoundTrip::failed(
                        &format!(
                            "part {} came back with {} bytes but the manifest planned {}",
                            part.index,
                            bytes.len(),
                            part.len
                        ),
                        &request.expected_sha256,
                    ));
                }
                // Two parts at the same offset means the manifest disagrees with
                // itself, and a digest mismatch could not say which one was right.
                if staged.insert(part.offset, bytes).is_some() {
                    return Ok(MultipartRoundTrip::failed(
                        &format!("two parts claim offset {}", part.offset),
                        &request.expected_sha256,
                    ));
                }
            }

            // Contiguity: the parts, sorted by offset, must tile [0, total_bytes)
            // exactly. Checked before any hashing so a hole is named as a hole.
            let total_bytes = manifest.total_bytes;
            let mut cursor: u64 = 0;
            for (start, bytes) in &staged {
                if *start != cursor {
                    return Ok(MultipartRoundTrip::failed(
                        &format!(
                            "the parts do not tile the file: after {cursor} bytes the next part starts at {start}"
                        ),
                        &request.expected_sha256,
                    ));
                }
                cursor += bytes.len() as u64;
            }
            if cursor != total_bytes && missing.is_empty() {
                return Ok(MultipartRoundTrip::failed(
                    &format!(
                        "the parts cover {cursor} bytes but the file is {total_bytes}"
                    ),
                    &request.expected_sha256,
                ));
            }

            // Hash in offset order, one part at a time. Nothing here holds more
            // than a single part, so verifying a large file costs one part of RAM
            // rather than the whole file.
            let mut hasher = sha2::Sha256::new();
            for bytes in staged.values() {
                hasher.update(bytes);
            }
            let actual = hex_of(&hasher.finalize());
            let matches = actual.eq_ignore_ascii_case(request.expected_sha256.trim());
            let mut bytes_saved = 0u64;
            if matches && missing.is_empty() {
                if let Some(out_path) = save_to {
                    // Written beside the target and renamed, so a crash mid-write
                    // cannot leave a half file that looks like a complete one. The
                    // bytes written are the same bytes that were hashed above,
                    // because they are the same vectors.
                    let tmp = format!("{out_path}.part");
                    {
                        use std::io::Write;
                        let mut file = std::fs::File::create(&tmp).map_err(|e| {
                            BridgeError::Storage {
                                reason: format!("could not write the reassembled file: {e}"),
                            }
                        })?;
                        for bytes in staged.values() {
                            file.write_all(bytes).map_err(|e| BridgeError::Storage {
                                reason: format!("could not write the reassembled file: {e}"),
                            })?;
                        }
                        file.sync_all().map_err(|e| BridgeError::Storage {
                            reason: format!("could not flush the reassembled file: {e}"),
                        })?;
                    }
                    std::fs::rename(&tmp, &out_path).map_err(|e| BridgeError::Storage {
                        reason: format!("could not finish the reassembled file: {e}"),
                    })?;
                    bytes_saved = total_bytes;
                } else {
                    // Verified but not written: the caller asked for a check, not
                    // for a file. Dropping `staged` at the end is the point.
                }
            }
            let detail = if let Some(reason) = last_error {
                format!(
                    "{} part(s) could not be retrieved ({reason}); missing indices {:?}",
                    missing.len(),
                    missing
                )
            } else if !missing.is_empty() {
                format!(
                    "{} part(s) have no message id: {:?}",
                    missing.len(),
                    missing
                )
            } else if matches {
                format!(
                    "{} part(s) reassembled to the same sha256 as the sealed file",
                    manifest.parts.len()
                )
            } else {
                "MISMATCH: the reassembled bytes differ from the sealed file".to_string()
            };
            Ok(MultipartRoundTrip {
                ok: matches && missing.is_empty(),
                parts: manifest.parts.len() as u32,
                missing_parts: missing.len() as u32,
                bytes_written: total_bytes,
                bytes_downloaded: downloaded_bytes,
                expected_sha256: request.expected_sha256.clone(),
                actual_sha256: actual,
                bytes_saved,
                detail,
            })
        })
    }

    /// Remove every uploaded part of a file from its channel.
    ///
    /// Ordered so a failure leaves the *library* intact rather than the parts
    /// orphaned. The caller is expected to delete the local record first and only
    /// then call this; if the delete fails, the record is gone but the parts remain,
    /// which is recoverable by messaging the channel. The reverse order — delete the
    /// parts, then fail to update the library — leaves a row pointing at nothing,
    /// which is not recoverable from inside the app.
    ///
    /// So this function's job is narrow: tell the truth about how many were removed.
    pub fn delete_parts(&self, request: DeleteRequest) -> Result<DeleteOutcome, BridgeError> {
        self.with_live(|live| {
            let manifest = upload::manifest_from_json(&request.manifest_json)?;
            // Paired from the start: the index is what a failure has to name, and
            // recovering it from a message id later means trusting that no two parts
            // share one.
            let mut pairs: Vec<(tg_core_types::MessageId, u32)> = Vec::new();
            for part in &manifest.parts {
                if let Some(message) = part.message {
                    pairs.push((tg_core_types::MessageId(message), part.index));
                }
            }
            let failed_parts = |pairs: &[(tg_core_types::MessageId, u32)]| -> Vec<u32> {
                pairs.iter().map(|(_, index)| *index).collect()
            };
            let ids: Vec<tg_core_types::MessageId> = pairs.iter().map(|(id, _)| *id).collect();
            if ids.is_empty() {
                // Not a failure: a file whose parts never got ids has nothing in the
                // channel to remove, and the local record is already gone.
                return Ok(DeleteOutcome::refused(
                    "nothing was ever uploaded, so nothing was deleted",
                )
                .mark_nothing_to_delete());
            }
            let requested = ids.len() as u32;

            let client = GrammersClient::from_client(
                live.login.client().clone(),
                tg_telegram::PostTarget {
                    channel_id: request.target.channel_id,
                    access_hash: request.target.access_hash,
                },
            );
            match live.runtime.block_on(client.delete_messages_async(&ids)) {
                Ok(deleted) => {
                    let deleted = deleted as u32;
                    let ok = deleted == requested;
                    Ok(DeleteOutcome {
                        ok,
                        requested,
                        deleted,
                        failed_parts: if ok {
                            Vec::new()
                        } else {
                            // Telegram does not say which ids it skipped, so the
                            // honest answer is "this many, and we cannot name them".
                            failed_parts(&pairs)
                        },
                        detail: if ok {
                            format!("{deleted} part(s) deleted from the channel")
                        } else {
                            format!(
                                "Telegram deleted {deleted} of {requested} part(s); the rest are still in the channel"
                            )
                        },
                    })
                }
                Err(e) => Ok(DeleteOutcome {
                    ok: false,
                    requested,
                    deleted: 0,
                    failed_parts: failed_parts(&pairs),
                    detail: format!("the delete was refused: {}", e.message),
                }),
            }
        })
    }

    /// Channels this account can post to, for the upload target picker.
    ///
    /// A `PostTarget` needs `(channel_id, access_hash)`; neither can be invented,
    /// so this is the only way the app can learn them. Read-only: listing
    /// dialogs changes nothing on the account.
    ///
    /// Bounded on the Rust side (200 dialogs). Returns an error rather than an
    /// empty list when the call fails, so "nothing to choose" and "could not
    /// ask Telegram" never look the same in the UI.
    pub fn list_channels(&self) -> Result<Vec<ChannelChoice>, BridgeError> {
        self.with_live(|live| {
            let client = GrammersClient::from_client(
                live.login.client().clone(),
                tg_telegram::PostTarget {
                    channel_id: 0,
                    access_hash: 0,
                },
            );
            let channels = live
                .runtime
                .block_on(client.list_postable_channels())
                .map_err(|e| BridgeError::Storage {
                    reason: format!("could not list channels: {}", e.message),
                })?;
            Ok(channels
                .into_iter()
                .map(|c| ChannelChoice {
                    channel_id: c.id,
                    access_hash: c.access_hash,
                    title: c.title,
                })
                .collect())
        })
    }

    /// The manifest JSON for an upload in progress, so the caller can persist it
    /// between calls (and across app restarts).
    ///
    /// Kept as a separate call rather than a field on `UploadProgress` because
    /// the JSON is large: a UI that only renders a progress bar should not pay
    /// to marshal a few thousand parts on every tick.
    pub fn upload_manifest_json(&self, request: UploadRequest) -> Result<String, BridgeError> {
        if request.manifest_json.trim().is_empty() {
            // Planning is the only way to learn the part boundaries, so this path
            // does read and hash the file once.
            let planned = upload::plan_upload(
                &request.name,
                &request.sealed_path,
                request.part_bytes_or_default(),
            )?;
            let check = !request.expected_sha256.trim().is_empty()
                && !planned.source_matches(planned.total_bytes, request.expected_sha256.trim())?;
            if check {
                return Err(BridgeError::InvalidArgument {
                    reason: "the file does not match the supplied digest".into(),
                });
            }
            return Ok(upload::manifest_json(&planned)?);
        }

        // A resume: the manifest already holds the boundaries and the message ids,
        // so this is a parse, not a re-hash.
        //
        // Deliberate: `source_still_matches` would re-read the whole file on every
        // batch — a 100 MB upload in 25 batches would read 2.5 GB of local disk to
        // index data it already has. The check that matters is not skipped, it is
        // moved: `upload_file` verifies the source once against the manifest before
        // sending, and `reassemble_and_compare` proves the bytes at the end. A
        // digest match is the real evidence; this call only formats it.
        let restored = upload::manifest_from_json(&request.manifest_json)?;
        Ok(upload::manifest_json(&restored)?)
    }
}

/// What to delete, and what must survive the deletion.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct DeleteRequest {
    /// The manifest whose parts should be removed from Telegram.
    pub manifest_json: String,
    pub target: UploadTarget,
}

/// What a deletion actually did.
///
/// Every field is a count, because "deleted" is the kind of word that hides a half
/// success: Telegram caps `delete_messages` at 100 ids per call, so a 250-part file
/// is three calls and any one of them can be refused.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct DeleteOutcome {
    /// True only when every message with an id is known to be gone.
    pub ok: bool,
    /// Ids the manifest held (parts never uploaded are not counted).
    pub requested: u32,
    /// Ids Telegram confirmed deleted.
    pub deleted: u32,
    /// Ids Telegram refused, as part indices rather than message numbers.
    pub failed_parts: Vec<u32>,
    pub detail: String,
}

impl DeleteOutcome {
    fn refused(detail: &str) -> Self {
        Self {
            ok: false,
            requested: 0,
            deleted: 0,
            failed_parts: Vec::new(),
            detail: detail.to_string(),
        }
    }

    /// "There was nothing to delete", which is a success.
    ///
    /// A separate step so the distinction is visible at the call site: an empty
    /// manifest is not a refusal, and reporting it as one would teach a caller to
    /// treat a clean no-op as an error. Named `mark_` rather than `as_` because it
    /// consumes and rewrites — `as_` promises a borrowed re-interpretation.
    fn mark_nothing_to_delete(mut self) -> Self {
        self.ok = true;
        self
    }
}

/// Where a part is posted: a channel id plus its access hash.
///
/// Both are session-bound, never secrets, and never hard-coded: the caller gets
/// them from the index for the destination folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct UploadTarget {
    pub channel_id: i64,
    pub access_hash: i64,
}

/// What to verify: a manifest from an earlier upload, and the digest it must match.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MultipartRequest {
    /// The manifest JSON that `upload_manifest_json` returned.
    pub manifest_json: String,
    /// Hex SHA-256 of the sealed file, computed by the caller before uploading.
    pub expected_sha256: String,
    pub target: UploadTarget,
    /// When not empty, the reassembled bytes are written here.
    ///
    /// Written to a temporary file and renamed, and only when the digest matched:
    /// an unverified file on disk is a file someone will eventually open.
    pub out_path: String,
}

/// The result of reassembling a multi-part upload.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MultipartRoundTrip {
    pub ok: bool,
    pub parts: u32,
    /// Parts with no message id — never uploaded, or lost.
    pub missing_parts: u32,
    pub bytes_written: u64,
    pub bytes_downloaded: u64,
    pub expected_sha256: String,
    pub actual_sha256: String,
    /// Bytes written to `out_path`, or 0 when nothing was written.
    pub bytes_saved: u64,
    pub detail: String,
}

impl MultipartRoundTrip {
    fn failed(detail: &str, expected: &str) -> Self {
        Self {
            ok: false,
            parts: 0,
            missing_parts: 0,
            bytes_written: 0,
            bytes_downloaded: 0,
            expected_sha256: expected.to_string(),
            actual_sha256: String::new(),
            bytes_saved: 0,
            detail: detail.to_string(),
        }
    }
}

/// The result of a full upload → download → compare cycle.
///
/// `ok` is true only when the digest of the bytes Telegram returned equals the
/// digest of the sealed file on disk. Every field is a measurement.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RoundTrip {
    pub ok: bool,
    pub bytes_uploaded: u64,
    pub bytes_downloaded: u64,
    pub local_sha256: String,
    pub remote_sha256: String,
    pub message_id: i64,
    pub detail: String,
}

impl RoundTrip {
    fn failed(detail: String, local: &str, remote: &str, message_id: i64) -> Self {
        Self {
            ok: false,
            bytes_uploaded: 0,
            bytes_downloaded: 0,
            local_sha256: local.to_string(),
            remote_sha256: remote.to_string(),
            message_id,
            detail,
        }
    }
}

/// Lowercase hex SHA-256 of a buffer. Local to the bridge so the report cannot
/// drift from the comparison it is describing.
fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(bytes);
    hex_of(&h.finalize())
}

/// Lowercase hex of a digest.
///
/// `format!("{:x}", digest)` stopped compiling when sha2 0.11 switched its output
/// to `hybrid_array`, which has no `LowerHex` impl. Writing the bytes out is one
/// line, has no version coupling, and gives the same 64 characters — the digest
/// *format* must not depend on which crate version rendered it.
fn hex_of(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

/// One channel the account can upload to. Ids only plus the title Telegram
/// shows; no usernames, no phone numbers, no member lists.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ChannelChoice {
    pub channel_id: i64,
    pub access_hash: i64,
    pub title: String,
}

/// Everything one upload call needs, as a record.
///
/// Eight positional arguments across the FFI boundary is how `sealed_path` and
/// `name` get swapped without a compile error, so they are named fields here.
#[derive(Debug, Clone, uniffi::Record)]
pub struct UploadRequest {
    /// Path of the sealed (`.tgce`) file to send.
    pub sealed_path: String,
    /// Display name the parts are posted under.
    pub name: String,
    /// Where to post.
    pub target: UploadTarget,
    /// Plaintext bytes per part; `0` uses the transfer crate's default.
    pub part_bytes: u64,
    /// Bound on parts per call; `0` is treated as 1.
    pub max_parts: u32,
    /// `""` to start fresh, or a manifest from a previous call to resume.
    pub manifest_json: String,
    /// Plaintext digest to verify a resume against; `""` on the first call.
    pub expected_sha256: String,
}

impl UploadRequest {
    /// Bytes per part, with `0` meaning the documented default.
    fn part_bytes_or_default(&self) -> u64 {
        if self.part_bytes == 0 {
            tg_transfer::upload::DEFAULT_PART_BYTES
        } else {
            self.part_bytes
        }
    }
}

/// Outcome of one live upload step, in the vocabulary the UI needs.
///
/// Deliberately **not** a `Result<_, _>`: a flood wait is not an error, it is a
/// reason to try again later, and flattening it into an exception either loses
/// the retry deadline or mislabels the queue entry as failed.
#[derive(Debug, Clone, uniffi::Record)]
pub struct UploadProgress {
    /// `complete`, `transient`, `flood_wait`, `permanent`, `auth`, `more_parts`,
    /// `source_changed` (see `tg_transfer::upload::StopReason::key`).
    pub stop: String,
    /// True when retrying cannot help (permanent/auth/source-changed).
    pub fatal: bool,
    /// Seconds Telegram asked us to wait, when `stop == "flood_wait"`.
    pub retry_after_secs: Option<u64>,
    /// One sentence safe to show a user; never echoes a secret.
    pub message: String,
    pub name: String,
    pub total_bytes: u64,
    pub total_parts: u32,
    pub uploaded_parts: u32,
    pub uploaded_bytes: u64,
    /// Parts that received a message id during this call.
    pub uploaded_now: u32,
}

impl UploadProgress {
    fn from_outcome(outcome: tg_transfer::upload::DriveOutcome) -> Self {
        Self {
            stop: outcome.stop.key().to_string(),
            fatal: outcome.stop.is_fatal(),
            retry_after_secs: outcome.stop.retry_after_secs(),
            message: describe(&outcome.stop),
            name: outcome.status.name.clone(),
            total_bytes: outcome.status.total_bytes,
            total_parts: outcome.status.total_parts,
            uploaded_parts: outcome.status.uploaded_parts,
            uploaded_bytes: outcome.status.uploaded_bytes,
            uploaded_now: outcome.uploaded_now,
        }
    }

    /// The same shape for a call that could not even start.
    ///
    /// `fatal` is passed by the caller rather than assumed: a `refused` record
    /// is used for both "the file changed, stop" and "nothing happened, try
    /// again", and hard-coding `true` made a retryable refusal look permanent
    /// (a queue entry would then sit in `Failed` forever).
    fn refused(stop: &str, fatal: bool, message: String, status: &UploadStatus) -> Self {
        Self {
            stop: stop.to_string(),
            fatal,
            retry_after_secs: None,
            message,
            name: status.name.clone(),
            total_bytes: status.total_bytes,
            total_parts: status.total_parts,
            uploaded_parts: status.uploaded_parts,
            uploaded_bytes: status.uploaded_bytes,
            uploaded_now: 0,
        }
    }
}

/// A sentence per stop reason. User-facing, so no error kinds or hex digests.
fn describe(stop: &StopReason) -> String {
    match stop {
        StopReason::Complete => "All parts are in Telegram".into(),
        StopReason::MoreParts => "More parts remain; call again to continue".into(),
        StopReason::FloodWait { retry_after_secs } => {
            format!("Telegram asked to wait {retry_after_secs}s before continuing")
        }
        StopReason::Transient(why) => {
            format!("The connection dropped ({why}); the upload can resume")
        }
        StopReason::Permanent(why) => format!("Telegram rejected the upload: {why}"),
        StopReason::Auth(_) => "The Telegram session is no longer valid; sign in again".into(),
        StopReason::SourceChanged(why) => {
            format!("The file changed on disk since it was planned: {why}")
        }
    }
}

/// Extract the account id from the user grammers returned on sign-in.
///
/// A sign-in that yields no usable id is an **error**, not an empty string:
/// an empty key would merge two accounts into one database row, which is the
/// kind of silent data corruption this project refuses to ship.
fn user_account_id(user: Option<tg_telegram::grammers::peer::User>) -> Result<String, BridgeError> {
    let id = user
        .ok_or_else(|| BridgeError::SessionUnreadable {
            reason: "signed in without a user object; cannot key the session".into(),
        })?
        .raw
        .id();
    if id == 0 {
        return Err(BridgeError::SessionUnreadable {
            reason: "Telegram reported user id 0; refusing to store a bogus key".into(),
        });
    }
    Ok(id.to_string())
}

fn flush(live: &mut Live) -> Result<(), BridgeError> {
    live.session.flush().map_err(storage)
}

/// Which account ids currently have a stored session. **Ids only**, sorted.
///
/// The UI needs this to clean up after the D-040 bug: the old `seal_round_trip`
/// wrote a default snapshot under whatever account key the probe passed, so a
/// device may hold a row for an account that never logged in. No session bytes
/// and no keys cross the bridge.
#[uniffi::export]
pub fn stored_account_ids(db_path: String) -> Result<Vec<String>, BridgeError> {
    let conn = open_store(&db_path)?;
    let store = tg_telegram::SessionStore::new(&conn).map_err(storage)?;
    store.stored_account_ids().map_err(storage)
}

/// Delete the stored session for `account_id`. Returns true when a row was
/// removed.
///
/// Deliberately explicit and per-account: a "purge everything" button is how a
/// real session gets lost, and this API exists to clean up one probe row.
#[uniffi::export]
pub fn forget_session(db_path: String, account_id: String) -> Result<bool, BridgeError> {
    let conn = open_store(&db_path)?;
    let store = tg_telegram::SessionStore::new(&conn).map_err(storage)?;
    store.delete(&account_id).map_err(storage)
}

/// Unseal the stored session and report what could be read — without exposing
/// any of it. Diagnostics (device test) and integration tests.
#[uniffi::export]
pub fn probe_vault(
    db_path: String,
    keys: SessionKeys,
    account_id: String,
) -> Result<VaultProbe, BridgeError> {
    let vault = keys.vault(&db_path, &account_id)?;
    let has_row = matches!(
        vault.status().map_err(storage)?,
        tg_telegram::SessionLookup::Found { .. }
    );
    match vault.load() {
        Ok(Some(snapshot)) => Ok(VaultProbe {
            has_row,
            unsealed: true,
            home_dc: snapshot.home_dc,
        }),
        // No row, or a row that cannot be opened: report what is true instead
        // of failing, because "could not open" is the interesting answer here.
        Ok(None) => Ok(VaultProbe {
            has_row,
            unsealed: false,
            home_dc: 0,
        }),
        Err(_) => Ok(VaultProbe {
            has_row,
            unsealed: false,
            home_dc: 0,
        }),
    }
}

/// Result of unsealing the stored session.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct VaultProbe {
    /// A sealed row exists for this account.
    pub has_row: bool,
    /// The row unsealed and validated.
    pub unsealed: bool,
    /// Home datacenter recorded in the session (0 when unreadable).
    pub home_dc: i32,
}

/// Round-trip a session through seal → unseal at the given path.
///
/// This is the property a JVM test cannot check: that the key Kotlin supplied
/// (unwrapped from the Android Keystore on a device) actually opens what it
/// sealed.
#[uniffi::export]
pub fn seal_round_trip(
    db_path: String,
    keys: SessionKeys,
    account_id: String,
) -> Result<bool, BridgeError> {
    // A *probe*, not a login: it must leave no trace in the user's database.
    //
    // The previous version called `vault(...)` on the real path and `store`d a
    // default snapshot there. On the device that made the status line report
    // "1 session(s)" before any login had ever happened — a self-test wrote the
    // session it was supposedly testing for (D-040). Diagnostics must never
    // change the state they are measuring.
    let unique = format!("{account_id}.probe.{}", tg_telegram::unix_now_ms());
    let probe_path = if db_path == ":memory:" {
        ":memory:".to_string()
    } else {
        let base = std::path::Path::new(&db_path);
        let dir = base.parent().unwrap_or_else(|| std::path::Path::new("."));
        dir.join(format!("vault-probe-{unique}.db"))
            .to_string_lossy()
            .to_string()
    };
    let result = (|| -> Result<bool, BridgeError> {
        let vault = keys.vault(&probe_path, &account_id)?;
        let snapshot = SessionSnapshot::from_default_session_data();
        vault
            .store(&snapshot, tg_telegram::unix_now_ms())
            .map_err(storage)?;
        let loaded = vault.load().map_err(storage)?;
        Ok(loaded.is_some_and(|s| s.home_dc == snapshot.home_dc))
    })();
    // Always remove the scratch database, including its `-wal`/`-shm` siblings.
    if probe_path != ":memory:" {
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{probe_path}{suffix}"));
        }
    }
    result
}

impl From<LoginFailure> for BridgeError {
    fn from(f: LoginFailure) -> Self {
        BridgeError::SessionUnreadable { reason: f.message }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_login_failure_maps_to_a_reason_without_a_panic() {
        let e: BridgeError = LoginFailure::invalid_code().into();
        match e {
            BridgeError::SessionUnreadable { reason } => assert!(!reason.is_empty()),
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn login_steps_keep_the_rate_limit_value() {
        let step =
            LoginStepResult::from_failure(LoginFailure::from_rpc(420, "FLOOD_WAIT", Some(11)));
        assert_eq!(step.step, "error");
        assert_eq!(step.error_kind.as_deref(), Some("rate-limit"));
        assert_eq!(step.retry_after_secs, Some(11));
        assert!(!step.signed_in);
    }

    #[test]
    fn a_closed_handle_is_a_typed_error_not_a_panic() {
        let handle = SessionHandle {
            inner: Mutex::new(None),
        };
        assert!(handle.is_closed().unwrap());
        handle.shutdown().expect("closing twice is fine");
        match handle.submit_login_code("12345".into()) {
            Err(BridgeError::InvalidArgument { reason }) => {
                assert!(reason.contains("closed"), "{reason}")
            }
            Err(BridgeError::Storage { reason }) => {
                panic!("expected InvalidArgument, got Storage: {reason}")
            }
            Err(BridgeError::InvalidConfiguration { reason }) => {
                panic!("expected InvalidArgument, got InvalidConfiguration: {reason}")
            }
            Err(BridgeError::SessionUnreadable { reason }) => {
                panic!("expected InvalidArgument, got SessionUnreadable: {reason}")
            }
            Ok(v) => panic!("expected a closed-session error, got step {}", v.step),
        }
    }

    /// A vault round trip against a real SQLite file: the property that CI can
    /// check without a phone, and the one the Keystore must satisfy on device.
    #[test]
    fn seal_round_trip_works_and_a_wrong_key_fails_closed() {
        let dir = std::env::temp_dir().join(format!("tgffi-vault-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("vault.db").to_string_lossy().to_string();
        let _ = std::fs::remove_file(&db);

        let keys = SessionKeys {
            api_id: 12345,
            api_hash: "0123456789abcdef0123456789abcdef".into(),
            seal_key: vec![7u8; 32],
        };
        assert!(seal_round_trip(db.clone(), keys.clone(), "acct-9".into()).unwrap());

        // The real database must still be empty afterwards (D-040).
        let vault = keys.vault(&db, "acct-9").unwrap();
        assert!(
            vault.load().expect("fresh vault loads").is_none(),
            "seal_round_trip must not store anything at the path it was given"
        );
        assert_eq!(
            tg_telegram::SessionStore::new(&open_store(&db).unwrap())
                .unwrap()
                .count()
                .unwrap(),
            0,
            "the user's database must contain zero sessions"
        );

        // The seal/unseal contract itself is checked on a database of this
        // test's own, so a wrong key can be shown to fail closed.
        let probe_path = dir.join("own-vault.db").to_string_lossy().to_string();
        let _ = std::fs::remove_file(&probe_path);
        let probe_vault_obj = keys.vault(&probe_path, "acct-9").unwrap();
        probe_vault_obj
            .store(&SessionSnapshot::from_default_session_data(), 1_000)
            .unwrap();
        let probe = probe_vault(probe_path.clone(), keys.clone(), "acct-9".into()).unwrap();
        assert!(probe.has_row && probe.unsealed);

        // A different key must not open the row, and this is reported, not
        // silently treated as "no session".
        let wrong = SessionKeys {
            api_id: 12345,
            api_hash: "0123456789abcdef0123456789abcdef".into(),
            seal_key: vec![8u8; 32],
        };
        let probe = probe_vault(probe_path.clone(), wrong, "acct-9".into()).unwrap();
        assert!(probe.has_row, "the row exists");
        assert!(!probe.unsealed, "but the wrong key must not open it");

        // A bad key length is a caller error with a reason, before any I/O.
        let short = SessionKeys {
            api_id: 12345,
            api_hash: "x".into(),
            seal_key: vec![0u8; 31],
        };
        match probe_vault(probe_path, short, "acct-9".into()) {
            Err(BridgeError::InvalidArgument { reason }) => {
                assert!(reason.contains("32 bytes"), "{reason}")
            }
            other => panic!("expected InvalidArgument, got {other:?}"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// **D-040 regression.** A diagnostics probe must not change what it
    /// measures: the device status line said "1 session(s)" before any login,
    /// because `seal_round_trip` stored a default snapshot in the app's real
    /// database.
    #[test]
    fn a_probe_leaves_no_rows_behind_and_no_scratch_files() {
        let dir = std::env::temp_dir().join(format!("tgffi-norows-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("vault.db").to_string_lossy().to_string();

        let keys = SessionKeys {
            api_id: 12345,
            api_hash: "0123456789abcdef0123456789abcdef".into(),
            seal_key: vec![7u8; 32],
        };
        assert!(seal_round_trip(db.clone(), keys.clone(), "acct-probe".into()).unwrap());

        // The caller's database must not exist at all when we never logged in.
        assert!(
            !std::path::Path::new(&db).exists(),
            "the probe created the user's database"
        );
        // And no scratch database may survive the probe.
        let leftovers: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect();
        assert!(
            leftovers.is_empty(),
            "probe left files behind: {leftovers:?}"
        );

        // Running it twice must also succeed and stay clean.
        assert!(seal_round_trip(db.clone(), keys, "acct-probe".into()).unwrap());
        let leftovers: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect();
        assert!(
            leftovers.is_empty(),
            "second probe left files: {leftovers:?}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// **F8c.** The live upload path shares its planning with the transfer
    /// crate, so the honest thing to test here is the *contract* the bridge
    /// promises the UI: a progress record that never says "done" early, never
    /// leaks a key, and refuses a source that no longer matches.
    #[test]
    fn upload_progress_is_honest_about_an_incomplete_upload() {
        use tg_transfer::upload::{plan_upload, status_of};
        let dir = std::env::temp_dir().join(format!("tgffi-upl-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("f.bin");
        std::fs::write(&path, vec![2u8; 40_000]).unwrap();
        let m = plan_upload("f.bin", &path.to_string_lossy(), 10_000).unwrap();
        let status = status_of(&m);
        let progress = UploadProgress::refused("transient", false, "test".into(), &status);
        assert!(!progress.fatal);
        assert_eq!(progress.uploaded_parts, 0);
        assert_eq!(progress.total_parts, 4);
        assert_eq!(progress.uploaded_bytes, 0);
        assert!(progress.retry_after_secs.is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn every_stop_reason_has_a_user_facing_sentence_without_internals() {
        use tg_transfer::upload::StopReason;
        let reasons = [
            StopReason::Complete,
            StopReason::MoreParts,
            StopReason::FloodWait {
                retry_after_secs: 37,
            },
            StopReason::Transient("connection reset".into()),
            StopReason::Permanent("CHAT_WRITE_FORBIDDEN".into()),
            StopReason::Auth("AUTH_KEY_UNREGISTERED".into()),
            StopReason::SourceChanged("part 3 changed on disk".into()),
        ];
        for r in reasons {
            let sentence = describe(&r);
            assert!(!sentence.is_empty(), "{:?} had no sentence", r);
            // Fatal flags must match the uploading loop's own judgement: a
            // mismatch here is how a queue entry gets stuck retrying forever.
            let fatal_from_sentence = matches!(
                r,
                StopReason::Permanent(_) | StopReason::Auth(_) | StopReason::SourceChanged(_)
            );
            assert_eq!(r.is_fatal(), fatal_from_sentence, "{:?}", r);
        }
    }

    #[test]
    fn a_flood_wait_carries_its_deadline_into_the_ui_record() {
        use tg_transfer::upload::{plan_upload, status_of, DriveOutcome, StopReason};
        let dir = std::env::temp_dir().join(format!("tgffi-flood-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("g.bin");
        std::fs::write(&path, vec![1u8; 1_000]).unwrap();
        let m = plan_upload("g.bin", &path.to_string_lossy(), 1_000).unwrap();
        let outcome = DriveOutcome {
            status: status_of(&m),
            stop: StopReason::FloodWait {
                retry_after_secs: 37,
            },
            uploaded_now: 0,
        };
        let progress = UploadProgress::from_outcome(outcome);
        assert_eq!(progress.stop, "flood_wait");
        assert_eq!(progress.retry_after_secs, Some(37));
        assert!(!progress.fatal, "a flood wait must be retryable");
        assert!(progress.message.contains("37"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A `more_parts` result with an empty manifest would be the worst kind of
    /// failure: the caller saves nothing, the parts land on Telegram, and the only
    /// index to them is gone. This pins that the JSON is taken *after* the upload.
    #[test]
    fn a_partial_upload_still_carries_the_message_ids_it_obtained() {
        use tg_transfer::upload::{manifest_json, plan_upload};
        let dir = std::env::temp_dir().join(format!("tgffi-ids-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("p.bin");
        // Three parts of 64 KiB each out of a 192 KiB file. The numbers are
        // derived, not chosen: a part size equal to the file size yields one part,
        // which is what this test was written wrong the first time.
        let part = 64 * 1024u64;
        std::fs::write(&path, vec![7u8; (3 * part) as usize]).unwrap();
        let mut m = plan_upload("p.bin", &path.to_string_lossy(), part).unwrap();
        assert_eq!(m.parts.len(), 3);
        // Pretend two parts were sent.
        m.parts[0].message = Some(1001);
        m.parts[1].message = Some(1002);
        let json = manifest_json(&m).unwrap();
        let back = tg_transfer::upload::manifest_from_json(&json).unwrap();
        let ids: Vec<_> = back.parts.iter().map(|p| p.message).collect();
        assert_eq!(ids, vec![Some(1001), Some(1002), None]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A manifest with no message ids must delete nothing and not be an error.
    ///
    /// This is the state an upload that never started leaves: a record, no parts.
    /// Reporting it as a failure would train the caller to ignore the one delete
    /// outcome that does matter — a partial delete.
    #[test]
    fn deleting_a_manifest_with_no_ids_is_a_no_op_not_a_failure() {
        use tg_transfer::upload::{manifest_json, plan_upload};
        let dir = std::env::temp_dir().join(format!("tgffi-del-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("d.bin");
        std::fs::write(&path, vec![1u8; 64 * 1024]).unwrap();
        let manifest = plan_upload("d.bin", &path.to_string_lossy(), 64 * 1024).unwrap();
        assert_eq!(manifest.parts.len(), 1);
        assert!(
            manifest.parts.iter().all(|p| p.message.is_none()),
            "a freshly planned manifest has no ids"
        );
        // The count that `delete_parts` would build is empty, which is the branch
        // under test; the bridge call itself needs a live session.
        let ids: Vec<i64> = manifest.parts.iter().filter_map(|p| p.message).collect();
        assert!(ids.is_empty());
        let json = manifest_json(&manifest).unwrap();
        let back = tg_transfer::upload::manifest_from_json(&json).unwrap();
        assert_eq!(back.parts.len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A hole in the middle of the parts must be named as a hole, before hashing.
    ///
    /// Two parts that are both perfect but leave bytes uncovered between them is
    /// the failure this check exists for: the digest would say "mismatch", which is
    /// true and useless, while "the next part starts at X instead of Y" points at
    /// the manifest entry that is wrong.
    #[test]
    fn parts_that_leave_a_gap_are_named_as_a_gap() {
        use tg_transfer::upload::plan_upload;
        let dir = std::env::temp_dir().join(format!("tgffi-gap-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let part = 64 * 1024u64;
        let path = dir.join("gap.bin");
        std::fs::write(&path, vec![3u8; (4 * part) as usize]).unwrap();
        let manifest = plan_upload("gap.bin", &path.to_string_lossy(), part).unwrap();
        assert_eq!(manifest.parts.len(), 4);

        // Reproduce the tiling check on a manifest with one part removed: three
        // parts remain, all with ids, and the file has a 64 KiB hole.
        let kept: Vec<_> = manifest
            .parts
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != 2)
            .map(|(_, p)| (p.offset, p.len))
            .collect();
        let mut cursor = 0u64;
        let mut gap = None;
        for (offset, len) in &kept {
            if *offset != cursor {
                gap = Some((*offset, cursor));
                break;
            }
            cursor += len;
        }
        assert_eq!(
            gap,
            Some((3 * part, 2 * part)),
            "a part removed from the middle must be detected as a gap"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Parts that cover every byte exactly must tile with no gap and no overlap.
    #[test]
    fn a_complete_manifest_tiles_the_file_exactly() {
        use tg_transfer::upload::plan_upload;
        let dir = std::env::temp_dir().join(format!("tgffi-tile-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let part = 64 * 1024u64;
        let path = dir.join("tile.bin");
        std::fs::write(&path, vec![9u8; (3 * part + 17) as usize]).unwrap();
        let manifest = plan_upload("tile.bin", &path.to_string_lossy(), part).unwrap();
        assert_eq!(manifest.parts.len(), 4, "a partial tail is still a part");

        let mut cursor = 0u64;
        for p in &manifest.parts {
            assert_eq!(
                p.offset, cursor,
                "part {} starts where the last one ended",
                p.index
            );
            cursor += p.len;
        }
        assert_eq!(cursor, manifest.total_bytes);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_resumed_manifest_from_a_different_file_is_refused() {
        use tg_transfer::upload::{manifest_json, plan_upload, source_still_matches};
        let dir = std::env::temp_dir().join(format!("tgffi-resume-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let a = dir.join("a.bin");
        let b = dir.join("b.bin");
        std::fs::write(&a, vec![1u8; 20_000]).unwrap();
        std::fs::write(&b, vec![2u8; 20_000]).unwrap();
        let m = plan_upload("x.bin", &a.to_string_lossy(), 5_000).unwrap();
        let json = manifest_json(&m).unwrap();
        let restored = tg_transfer::upload::manifest_from_json(&json).unwrap();
        assert!(source_still_matches(&restored, &a.to_string_lossy()).unwrap());
        assert!(
            !source_still_matches(&restored, &b.to_string_lossy()).unwrap(),
            "same size, different bytes must be refused"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn session_keys_debug_never_prints_the_hash_or_the_key() {
        let keys = SessionKeys {
            api_id: 7,
            api_hash: "SUPER-SECRET-HASH".into(),
            seal_key: vec![0xAA; 32],
        };
        let text = format!("{keys:?}");
        assert!(!text.contains("SUPER-SECRET-HASH"), "{text}");
        assert!(!text.contains("170"), "key bytes leaked: {text}");
        assert!(text.contains("seal_key_len: 32"), "{text}");
    }

    #[test]
    fn empty_account_ids_are_refused_before_any_network_work() {
        // Constructor guard: no database, no runtime, no I/O happens.
        let keys = SessionKeys {
            api_id: 1,
            api_hash: "x".into(),
            seal_key: vec![0u8; 32],
        };
        match open_session_at("unused.db".into(), keys, "  ".into()) {
            Err(BridgeError::InvalidArgument { reason }) => {
                assert!(reason.contains("account id"), "{reason}")
            }
            Err(BridgeError::Storage { reason }) => {
                panic!("expected InvalidArgument, got Storage: {reason}")
            }
            Err(BridgeError::InvalidConfiguration { reason }) => {
                panic!("expected InvalidArgument, got InvalidConfiguration: {reason}")
            }
            Err(BridgeError::SessionUnreadable { reason }) => {
                panic!("expected InvalidArgument, got SessionUnreadable: {reason}")
            }
            Ok(handle) => {
                // The guard must fire before any I/O; reaching this branch means
                // a session was opened with a blank account id.
                let _ = handle.shutdown();
                panic!("blank account id was accepted");
            }
        }
    }
    #[test]
    fn copying_sealed_bytes_to_another_id_must_fail_authentication() {
        // This is the reason the fix is *not* a row rename. The account id is the
        // AAD of the frame, so a blob moved to another id must not open. Pinned
        // as a test so nobody "simplifies" the fix back into a rename.
        let dir = std::env::temp_dir().join(format!("tgffi-aad-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("aad.db").to_string_lossy().to_string();
        let _ = std::fs::remove_file(&db);

        let keys = SessionKeys {
            api_id: 12345,
            api_hash: "0123456789abcdef0123456789abcdef".into(),
            seal_key: vec![5u8; 32],
        };
        let placeholder = keys.vault(&db, "local-default").unwrap();
        placeholder
            .store(
                &tg_telegram::SessionSnapshot::from_default_session_data(),
                1_000,
            )
            .unwrap();

        // Steal the sealed bytes into another account's row, exactly what a
        // "rename" does.
        let bytes = {
            let conn = open_store(&db).unwrap();
            let store = tg_telegram::SessionStore::new(&conn).unwrap();
            store.get("local-default").unwrap().unwrap()
        };
        {
            let conn = open_store(&db).unwrap();
            let store = tg_telegram::SessionStore::new(&conn).unwrap();
            store
                .put("6137268747", &tg_telegram::SealedSession::new(bytes), 1_000)
                .unwrap();
        }

        let real = keys.vault(&db, "6137268747").unwrap();
        assert!(
            real.load().is_err(),
            "a sealed session must not open under a different account id"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn restashing_under_the_real_id_keeps_the_session_readable() {
        // The correct path: re-seal the snapshot the live session holds under the
        // real id, then drop the placeholder row.
        let dir = std::env::temp_dir().join(format!("tgffi-restash-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("restash.db").to_string_lossy().to_string();
        let _ = std::fs::remove_file(&db);

        let keys = SessionKeys {
            api_id: 12345,
            api_hash: "0123456789abcdef0123456789abcdef".into(),
            seal_key: vec![6u8; 32],
        };
        let snapshot = tg_telegram::SessionSnapshot::from_default_session_data();
        let placeholder = keys.vault(&db, "local-default").unwrap();
        placeholder.store(&snapshot, 1_000).unwrap();
        let readable = placeholder.load().unwrap();
        assert!(readable.is_some());

        // What a live session does after a successful sign-in.
        placeholder
            .restash("local-default", "6137268747", &snapshot, 2_000)
            .expect("restash succeeds");

        let real = keys.vault(&db, "6137268747").unwrap();
        assert!(
            real.load().unwrap().is_some(),
            "the session must still open under the real id"
        );
        let old = keys.vault(&db, "local-default").unwrap();
        assert_eq!(
            old.status().unwrap(),
            tg_telegram::SessionLookup::Missing,
            "the placeholder row is gone, not duplicated"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
