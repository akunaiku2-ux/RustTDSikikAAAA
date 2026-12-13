//! Real MTProto client over grammers (`SenderPool` + `Client`).
//!
//! Two halves on purpose:
//!
//! * **Pure logic** ([`plan_range`], [`RemoteDocument`], [`batch`],
//!   [`validate_part`]) — no I/O, unit-tested here. Off-by-one and flood
//!   mistakes live in this half, so it must be testable without a network.
//! * **The adapter** ([`GrammersClient`]) — thin mapping onto
//!   `Client::upload_stream`, `Client::send_message(..document(..))`,
//!   `Client::iter_download` and `Client::delete_messages`. It is compiled
//!   unconditionally (so CI proves it builds for `aarch64-linux-android`) but
//!   **cannot be constructed in tests**: there is no live Telegram session in
//!   CI, and pretending otherwise would be a lie.
//!
//! `RemoteDocument` implements `grammers_client::media::Downloadable` for *our*
//! type instead of fishing a grammers `Document` back out of a message. The
//! only thing the trait actually needs is an `InputFileLocation`, which the
//! caller obtains from grammers during indexing — so this module never guesses
//! at constructor signatures.
//!
//! Honest limitations, recorded rather than discovered later:
//! * `iter_download` skips whole chunks, so a non-aligned `offset` is fetched
//!   and then sliced: the bytes are exact, the request is slightly larger.
//! * [`TgClient::download_range`] collects into memory. It is meant for one
//!   part-sized read; streaming a whole file is `tg-stream`'s job.
//! * Telegram caps `delete_messages` at 100 ids per call; [`batch`] enforces it
//!   instead of letting the server reject the request.

use crate::invocation::{classify_transport, TransportFailure};
use crate::{BoxFuture, DocumentRef, ErrorKind, PartUpload, TgClientAsync, TgError};
use grammers_client::media::Downloadable;
use grammers_client::tl::enums::InputFileLocation;
use grammers_client::{Client, SenderPool};
use std::sync::Arc;
use tg_core_types::MessageId;

/// Telegram's maximum number of message ids per `delete_messages` call.
pub const DELETE_BATCH_MAX: usize = 100;
/// Smallest chunk the download iterator accepts (1 KiB, must divide evenly).
pub const DOWNLOAD_MIN_CHUNK: u32 = 1024;
/// Largest chunk the iterator accepts per request.
pub const DOWNLOAD_MAX_CHUNK: u32 = 1 << 20;

/// A byte range translated into download-iterator settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RangePlan {
    /// Chunk size to configure on the iterator.
    pub chunk_size: u32,
    /// Whole chunks to skip before reading.
    pub skip_chunks: i32,
    /// Bytes to discard from the front of the first returned chunk.
    pub trim_front: usize,
    /// Exact number of bytes the caller asked for.
    pub take: usize,
}

/// Translate `(offset, length, file_size)` into iterator settings.
///
/// Guarantees, all tested below:
/// * `take` never exceeds what the file can supply (clamped to `file_size`);
/// * a zero-length request, or an offset past the end, yields `take == 0`;
/// * the chunk size stays inside Telegram's accepted range.
pub fn plan_range(offset: u64, length: u64, file_size: u64) -> RangePlan {
    let start = offset.min(file_size);
    let available = file_size - start;
    let take = length.min(available) as usize;

    let chunk_size = if take == 0 {
        DOWNLOAD_MIN_CHUNK
    } else {
        DOWNLOAD_MAX_CHUNK
    };

    RangePlan {
        chunk_size,
        skip_chunks: (start / u64::from(chunk_size)) as i32,
        trim_front: (start % u64::from(chunk_size)) as usize,
        take,
    }
}

/// Split message ids into server-accepted batches (never more than 100).
pub fn batch(messages: &[MessageId]) -> Vec<&[MessageId]> {
    if messages.is_empty() {
        return Vec::new();
    }
    messages.chunks(DELETE_BATCH_MAX).collect()
}

/// Reject parts Telegram would refuse before a byte leaves the device.
pub fn validate_part(part: &PartUpload) -> Result<(), TgError> {
    if part.name.trim().is_empty() {
        return Err(TgError::permanent(
            "part name is empty (Telegram derives the file type from the extension)",
        ));
    }
    if part.size == 0 {
        return Err(TgError::invalid_argument("part has zero bytes"));
    }
    if part.size > i32::MAX as u64 {
        return Err(TgError::invalid_argument(
            "part exceeds 2 GiB; split it into smaller parts",
        ));
    }
    Ok(())
}

/// A document we can download from, described only by what the trait needs.
#[derive(Debug, Clone)]
pub struct RemoteDocument {
    /// Telegram file location (from indexing a message).
    pub location: InputFileLocation,
    /// File size in bytes, used to clamp ranges.
    pub size: u64,
}

impl RemoteDocument {
    pub fn new(location: InputFileLocation, size: u64) -> Self {
        Self { location, size }
    }
}

impl Downloadable for RemoteDocument {
    fn to_raw_input_location(&self) -> Option<InputFileLocation> {
        Some(self.location.clone())
    }

    fn size(&self) -> Option<usize> {
        usize::try_from(self.size).ok()
    }
}

/// Where to post a part: bare Telegram channel id plus its access hash.
///
/// Both values come from the index (they are not secrets, but they are
/// session-bound, so they are never hard-coded).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PostTarget {
    /// Bare channel id (positive, without the `-100` prefix).
    pub channel_id: i64,
    /// `access_hash` for that channel.
    pub access_hash: i64,
}

/// A channel this account can post to, as reported by Telegram.
///
/// `id` is the bare id; `access_hash` is the credential Telegram issues for this
/// account to reach it. Both are required — a channel id alone is not usable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PostableChannel {
    /// Bare channel id, positive, without the `-100` prefix.
    pub id: i64,
    /// Hash Telegram issued for this account/channel pair.
    pub access_hash: i64,
    /// Title as shown in Telegram. Never a phone number or a username.
    pub title: String,
}

impl PostableChannel {
    /// Convert a raw `Chat`, returning `None` for anything that cannot be posted
    /// to (basic groups, chats the account has left, error variants).
    /// Build from a dialog's peer, which is the shape grammers 0.12 exposes:
    /// `Dialog.peer` is a public field, and `Peer::Channel(..)` wraps a Channel
    /// that carries the hash this account needs. Reading the crate source is what
    /// established this (see the CI probe step), not guesswork.
    fn from_dialog(dialog: &grammers_client::peer::Dialog) -> Option<Self> {
        use grammers_client::peer::Peer as P;
        match &dialog.peer {
            // Broadcast channels and megagroups both arrive as `Peer::Channel`.
            P::Channel(channel) => {
                let r = dialog.peer_ref();
                Some(Self {
                    // `PeerId::bot_api_id()` is the bare positive id we need;
                    // the `-100` prefix is a Bot-API convention applied by callers.
                    id: peer_bare_id(r.id)?,
                    access_hash: peer_auth_hash(r.auth),
                    title: channel.title().to_string(),
                })
            }
            // Groups are not post targets in this app yet; a group id and a
            // channel id share a number space, so mixing them would be a bug.
            _ => None,
        }
    }
}

/// The bare positive id behind a `PeerId`, or `None` for non-channel peers.
///
/// `PeerId::bare_id()` and `PeerId::kind()` are the documented accessors
/// (grammers-session 0.12 `peer.rs`); the `-100` prefix is a Bot-API convention
/// applied by callers, so the number stored here is the bare channel id.
fn peer_bare_id(id: grammers_client::session::types::PeerId) -> Option<i64> {
    use grammers_client::session::types::PeerKind;
    match id.kind() {
        PeerKind::Channel => id.bare_id(),
        _ => None,
    }
}

/// The numeric `access_hash` behind a `PeerAuth` (never optional: `PeerAuth` is a
/// non-optional wrapper around the i64 hash).
fn peer_auth_hash(auth: grammers_client::session::types::PeerAuth) -> i64 {
    auth.hash()
}

impl PostTarget {
    fn to_peer(self) -> grammers_client::session::types::PeerRef {
        grammers_client::session::types::PeerRef {
            id: grammers_client::session::types::PeerId::channel_unchecked(self.channel_id),
            auth: grammers_client::session::types::PeerAuth::from_hash(self.access_hash),
        }
    }
}

/// The live grammers-backed client.
pub struct GrammersClient {
    client: Client,
    target: PostTarget,
}

impl GrammersClient {
    /// Build a pool around `session` (our [`crate::DbSession`]) and return the
    /// client plus the runner that must be spawned on the tokio runtime.
    ///
    /// The caller owns the runner: dropping it stops all I/O, which is the
    /// shutdown path we want explicit rather than implicit.
    pub fn connect<S>(
        session: Arc<S>,
        api_id: i32,
        target: PostTarget,
    ) -> (Self, grammers_client::sender::SenderPoolRunner)
    where
        S: grammers_client::session::Session,
        S::Error: std::error::Error + Send + Sync + 'static,
    {
        let pool = SenderPool::new(session, api_id);
        let client = Client::new(pool.handle);
        (Self { client, target }, pool.runner)
    }

    /// Wrap an existing client (login flows that already own a pool).
    pub fn from_client(client: Client, target: PostTarget) -> Self {
        Self { client, target }
    }

    /// Underlying grammers client, for calls this crate does not wrap yet
    /// (`request_login_code`, `sign_in`, `iter_dialogs`, `invoke`…).
    pub fn inner(&self) -> &Client {
        &self.client
    }

    /// Upload one part and post it as a document. Async on purpose: the
    /// synchronous [`TgClient`] methods cannot await, so they are not
    /// implemented here (see the module docs and `docs/STATUS.md`).
    pub async fn upload_part_async(
        &self,
        part: &PartUpload,
        bytes: Vec<u8>,
    ) -> Result<DocumentRef, TgError> {
        validate_part(part)?;
        if bytes.len() as u64 != part.size {
            return Err(TgError::invalid_argument(format!(
                "declared size {} does not match the {} bytes handed to the wire",
                part.size,
                bytes.len()
            )));
        }
        let size = bytes.len();
        let mut cursor = std::io::Cursor::new(bytes);
        let uploaded = self
            .client
            .upload_stream(&mut cursor, size, part.name.clone())
            .await
            .map_err(|e| {
                let classified = classify_io_error(&e);
                TgError {
                    kind: classified.kind,
                    message: classified.message,
                    retry_after_secs: classified.retry_after_secs,
                }
            })?;

        let message = self
            .client
            .send_message(
                self.target.to_peer(),
                grammers_client::message::InputMessage::new().document(uploaded),
            )
            .await
            .map_err(|e| TgError::from_invocation(&e))?;

        Ok(DocumentRef {
            channel: part.channel,
            message: MessageId(i64::from(message.id())),
            size: part.size,
            file_id: None,
        })
    }

    /// List the channels this account is already in, newest dialog first.
    ///
    /// Needed because a `PostTarget` is `(channel_id, access_hash)` and neither
    /// can be invented: both are issued by Telegram. This is the only supported
    /// way in this codebase to obtain them, and it is **read-only** — listing
    /// dialogs must never change the account (D-040's rule applied here).
    ///
    /// Only channels and supergroups are returned: a private chat or Saved
    /// Messages cannot be a `PostTarget` (`to_peer` builds a channel peer), and
    /// offering something that cannot be posted to would be a lie in a menu.
    pub async fn list_postable_channels(&self) -> Result<Vec<PostableChannel>, TgError> {
        let mut out = Vec::new();
        let mut dialogs = self.client.iter_dialogs();
        // Bounded: a large account has thousands of dialogs and this call blocks
        // the FFI thread. The UI is a picker, not an archive browser.
        const MAX_DIALOGS: usize = 200;
        let mut seen = 0usize;
        loop {
            let next = dialogs
                .next()
                .await
                .map_err(|e| TgError::from_invocation(&e))?;
            let Some(dialog) = next else { break };
            seen += 1;
            if seen > MAX_DIALOGS {
                break;
            }
            if let Some(channel) = PostableChannel::from_dialog(&dialog) {
                out.push(channel);
            }
        }
        Ok(out)
    }

    /// Fetch a document we posted earlier and return its bytes.
    ///
    /// This exists for one reason: **verification**. An upload that returns `Ok`
    /// proves only that Telegram accepted the request. Checking that the bytes
    /// came back identical is the only honest test of "the upload worked", and
    /// doing it needs the message the send returned.
    ///
    /// `message_id` is the id from [`crate::DocumentRef`].
    pub async fn download_posted_document(
        &self,
        message_id: i32,
    ) -> Result<Vec<u8>, TgError> {
        let messages = self
            .client
            .get_messages_by_id(self.target.to_peer(), &[message_id])
            .await
            .map_err(|e| TgError::from_invocation(&e))?;
        let message = messages
            .into_iter()
            .flatten()
            .next()
            .ok_or_else(|| TgError {
                kind: crate::ErrorKind::Permanent,
                message: format!("message {message_id} is not in this channel"),
                retry_after_secs: None,
            })?;
        let media = message.media().ok_or_else(|| TgError {
            kind: crate::ErrorKind::Permanent,
            message: format!("message {message_id} has no media"),
            retry_after_secs: None,
        })?;
        let document = match media {
            grammers_client::media::Media::Document(d) => d,
            other => {
                let _ = other;
                return Err(TgError {
                    kind: crate::ErrorKind::Permanent,
                    message: "the message carries a photo, not a document".into(),
                    retry_after_secs: None,
                });
            }
        };

        let mut iter = self.client.iter_download(&document);
        let mut out = Vec::new();
        while let Some(chunk) = iter
            .next()
            .await
            .map_err(|e| TgError::from_invocation(&e))?
        {
            out.extend_from_slice(&chunk);
        }
        Ok(out)
    }

    /// Read an exact byte range of a document.
    pub async fn download_range_async(
        &self,
        doc: &DocumentRef,
        remote: &RemoteDocument,
        offset: u64,
        length: u64,
    ) -> Result<Vec<u8>, TgError> {
        let plan = plan_range(offset, length, doc.size.min(remote.size));
        if plan.take == 0 {
            return Ok(Vec::new());
        }
        let mut iter = self
            .client
            .iter_download(remote)
            .chunk_size(plan.chunk_size as i32)
            .skip_chunks(plan.skip_chunks);

        let mut out = Vec::with_capacity(plan.take);
        let mut first_chunk = true;
        while out.len() < plan.take {
            let Some(chunk) = iter
                .next()
                .await
                .map_err(|e| TgError::from_invocation(&e))?
            else {
                break;
            };
            let start = if first_chunk {
                plan.trim_front.min(chunk.len())
            } else {
                0
            };
            first_chunk = false;
            let want = plan.take - out.len();
            let end = (start + want).min(chunk.len());
            out.extend_from_slice(&chunk[start..end]);
        }

        if out.len() != plan.take {
            return Err(TgError {
                kind: ErrorKind::Transient,
                message: format!("short read: wanted {} bytes, got {}", plan.take, out.len()),
                retry_after_secs: None,
            });
        }
        Ok(out)
    }

    /// Delete message ids, splitting into server-accepted batches.
    pub async fn delete_messages_async(&self, messages: &[MessageId]) -> Result<usize, TgError> {
        let mut deleted = 0usize;
        for group in batch(messages) {
            let ids: Vec<i32> = group.iter().map(|m| m.0 as i32).collect();
            deleted += self
                .client
                .delete_messages(self.target.to_peer(), &ids)
                .await
                .map_err(|e| TgError::from_invocation(&e))?;
        }
        Ok(deleted)
    }
}

fn classify_io_error(err: &std::io::Error) -> crate::invocation::Classified {
    use std::io::ErrorKind as IoKind;
    let transport = match err.kind() {
        IoKind::UnexpectedEof => Some(TransportFailure::Dropped),
        _ => None,
    };
    match transport {
        Some(t) => classify_transport(t),
        None => crate::invocation::classify_io(err.kind()),
    }
}

impl TgClientAsync for GrammersClient {
    fn upload_part<'a>(
        &'a self,
        part: &'a PartUpload,
        bytes: Vec<u8>,
    ) -> BoxFuture<'a, Result<DocumentRef, TgError>> {
        Box::pin(self.upload_part_async(part, bytes))
    }

    fn download_range<'a>(
        &'a self,
        doc: &'a DocumentRef,
        remote: &'a RemoteDocument,
        offset: u64,
        length: u64,
    ) -> BoxFuture<'a, Result<Vec<u8>, TgError>> {
        Box::pin(self.download_range_async(doc, remote, offset, length))
    }

    fn delete_messages<'a>(
        &'a self,
        messages: &'a [MessageId],
    ) -> BoxFuture<'a, Result<usize, TgError>> {
        Box::pin(self.delete_messages_async(messages))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PartUpload;
    use tg_core_types::ChannelId;

    fn part(name: &str, size: u64) -> PartUpload {
        PartUpload {
            channel: ChannelId(7),
            name: name.to_string(),
            size,
        }
    }

    #[test]
    fn range_plan_is_exact_for_aligned_reads() {
        let p = plan_range(1 << 20, 4096, 8 << 20);
        assert_eq!(p.chunk_size, DOWNLOAD_MAX_CHUNK);
        assert_eq!(p.skip_chunks, 1);
        assert_eq!(p.trim_front, 0);
        assert_eq!(p.take, 4096);
    }

    #[test]
    fn unaligned_offset_is_trimmed_not_lost() {
        let p = plan_range(1000, 10, 1 << 20);
        assert_eq!(p.skip_chunks, 0);
        assert_eq!(p.trim_front, 1000);
        assert_eq!(p.take, 10);
    }

    #[test]
    fn range_is_clamped_at_end_of_file() {
        let p = plan_range(100, 1000, 150);
        assert_eq!(p.take, 50, "must not read past the end");
    }

    #[test]
    fn offset_past_end_yields_empty_read() {
        assert_eq!(plan_range(500, 10, 100).take, 0);
        assert_eq!(plan_range(0, 10, 0).take, 0);
        assert_eq!(plan_range(0, 0, 100).take, 0);
    }

    #[test]
    fn chunk_size_is_always_accepted_by_telegram() {
        for (off, len, size) in [
            (0u64, 0u64, 0u64),
            (0, 1, 1),
            (1, 1, 2),
            (0, 3 << 20, 3 << 20),
            (12_345, 67, 1 << 30),
        ] {
            let p = plan_range(off, len, size);
            assert!(
                p.chunk_size >= DOWNLOAD_MIN_CHUNK && p.chunk_size <= DOWNLOAD_MAX_CHUNK,
                "{p:?}"
            );
            assert_eq!(p.chunk_size % DOWNLOAD_MIN_CHUNK, 0, "must divide evenly");
        }
    }

    #[test]
    fn batching_never_exceeds_the_server_limit() {
        let msgs: Vec<MessageId> = (1..=250).map(MessageId).collect();
        let groups = batch(&msgs);
        assert_eq!(groups.len(), 3);
        assert_eq!(groups[0].len(), 100);
        assert_eq!(groups[1].len(), 100);
        assert_eq!(groups[2].len(), 50);
        assert!(groups.iter().all(|g| g.len() <= DELETE_BATCH_MAX));
        // No id is dropped or duplicated by the split.
        let flat: Vec<i64> = groups.iter().flat_map(|g| g.iter().map(|m| m.0)).collect();
        assert_eq!(flat, (1..=250).collect::<Vec<_>>());
    }

    #[test]
    fn empty_delete_list_produces_no_calls() {
        assert!(batch(&[]).is_empty());
        assert_eq!(batch(&[MessageId(5)]).len(), 1);
    }

    #[test]
    fn zero_byte_parts_are_rejected_before_upload() {
        assert!(validate_part(&part("a.bin", 0)).is_err());
    }

    #[test]
    fn empty_names_are_rejected() {
        assert!(validate_part(&part("   ", 10)).is_err());
        assert!(validate_part(&part("", 10)).is_err());
    }

    #[test]
    fn parts_over_two_gib_are_rejected() {
        assert!(validate_part(&part("big.bin", i32::MAX as u64 + 1)).is_err());
        assert!(validate_part(&part("ok.bin", i32::MAX as u64)).is_ok());
    }

    #[test]
    fn remote_document_reports_size_and_location() {
        let loc = InputFileLocation::InputDocumentFileLocation(
            grammers_client::tl::types::InputDocumentFileLocation {
                id: 42,
                access_hash: -7,
                file_reference: vec![1, 2, 3],
                thumb_size: String::new(),
            },
        );
        let doc = RemoteDocument::new(loc.clone(), 4096);
        assert_eq!(doc.size(), Some(4096));
        assert!(doc.to_raw_input_location().is_some());
    }
}
