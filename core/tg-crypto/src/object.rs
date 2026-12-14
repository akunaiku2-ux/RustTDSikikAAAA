//! Whole-object operations: seal plaintext into a TGCE blob and open ranges of
//! it back.
//!
//! These are the functions the transfer engine and the streaming server call.
//! They are deliberately *not* streaming: a part is at most 1.9 GB and the
//! caller already works part-by-part, so an explicit in-memory API is simpler
//! to test. `tg-stream` will add a chunk-at-a-time reader on top of
//! [`open_range`], which is already the seekable primitive.

use crate::container::{header_hash, AadMode, RecordLayout};
use crate::kdf::xor_keystream;
use crate::slots::{unwrap_content_key, wrap_content_key, KeyMaterial, WrappedSlot};
use crate::{
    base64_encode, nonce_prefix, sha256_hex, CoreError, CoreResult, Key32, NameProtection,
    ObjectHeader, DEFAULT_CHUNK_SIZE, FORMAT_MAGIC, FORMAT_VERSION, MAX_SLOTS, TAG_LEN,
};

/// What to encrypt, and who may open it.
pub struct SealRequest<'a> {
    /// Plaintext bytes.
    pub plaintext: &'a [u8],
    /// File name. Stored encrypted (length-preserving) by default.
    pub name: &'a str,
    /// Optional MIME type. Plaintext; MIME leaks the *kind* of file, which the
    /// spec accepts (it can be turned into a random label by the UI later).
    pub mime: Option<&'a str>,
    /// Plaintext chunk size. `None` uses [`DEFAULT_CHUNK_SIZE`].
    pub chunk_size: Option<u32>,
    /// Every secret that should open this object (1–8).
    pub key_material: Vec<KeyMaterial>,
}

/// A sealed object.
pub struct SealedObject {
    /// `header_len_u32(LE) || header_json || records`
    pub blob: Vec<u8>,
    /// Parsed header (also present in the blob).
    pub header: ObjectHeader,
}

/// Encrypt `request.plaintext` into a TGCE blob.
pub fn seal(request: SealRequest<'_>) -> CoreResult<SealedObject> {
    let chunk_size = request.chunk_size.unwrap_or(DEFAULT_CHUNK_SIZE);
    validate_chunk_size(chunk_size)?;
    if request.key_material.is_empty() {
        return Err(CoreError::InvalidArgument(
            "at least one key slot is required".into(),
        ));
    }
    if request.key_material.len() > MAX_SLOTS {
        return Err(CoreError::InvalidArgument(format!(
            "at most {MAX_SLOTS} key slots are supported"
        )));
    }

    // One random content key per object, wrapped once per secret.
    let content_key = Key32::generate();
    let mut slots: Vec<WrappedSlot> = Vec::with_capacity(request.key_material.len());
    for material in &request.key_material {
        slots.push(wrap_content_key(&content_key, material)?);
    }

    let mut prefix = [0u8; crate::NONCE_PREFIX_LEN];
    {
        getrandom::fill(&mut prefix).expect("OS CSPRNG failed");
    }

    let name_ct = xor_keystream(&content_key, &prefix, request.name.as_bytes())?;
    let header = ObjectHeader {
        format: FORMAT_MAGIC.to_string(),
        v: FORMAT_VERSION,
        chunk_size,
        nonce_prefix_b64: base64_encode(&prefix),
        tag_len: TAG_LEN as u8,
        plaintext_size: request.plaintext.len() as u64,
        plaintext_sha256: sha256_hex(request.plaintext),
        name: NameProtection::Sealed {
            cipher_b64: base64_encode(&name_ct),
        },
        mime: request.mime.map(str::to_string),
        slots,
    };
    header.validate()?;

    let header_bytes = header.to_bytes()?;
    let hash = header_hash(&header_bytes);
    let layout = RecordLayout::new(&header, header_bytes.len())?;

    let mut blob = Vec::with_capacity(layout.data_offset as usize + request.plaintext.len() + 64);
    blob.extend_from_slice(&(header_bytes.len() as u32).to_le_bytes());
    blob.extend_from_slice(&header_bytes);

    let mut index = 0u64;
    let mut offset = 0usize;
    while offset < request.plaintext.len() {
        let end = (offset + chunk_size as usize).min(request.plaintext.len());
        let record = crate::encrypt_record(
            &content_key,
            &prefix,
            AadMode::HeaderBound,
            &hash,
            index,
            &request.plaintext[offset..end],
        )?;
        blob.extend_from_slice(&record);
        offset = end;
        index += 1;
    }

    Ok(SealedObject { blob, header })
}

/// Split a blob into its header bytes and the record area.
pub fn split_blob(blob: &[u8]) -> CoreResult<(Vec<u8>, &[u8])> {
    if blob.len() < 4 {
        return Err(CoreError::InvalidArgument(
            "blob shorter than its length prefix".into(),
        ));
    }
    let len = u32::from_le_bytes([blob[0], blob[1], blob[2], blob[3]]) as usize;
    if len > crate::MAX_HEADER_BYTES {
        return Err(CoreError::InvalidArgument(
            "header length prefix too large".into(),
        ));
    }
    let end = 4 + len;
    if blob.len() < end {
        return Err(CoreError::InvalidArgument(
            "blob truncated inside the header".into(),
        ));
    }
    Ok((blob[4..end].to_vec(), &blob[end..]))
}

/// Parse a blob's header without any key.
pub fn open_header(blob: &[u8]) -> CoreResult<ObjectHeader> {
    let (header_bytes, _) = split_blob(blob)?;
    ObjectHeader::from_bytes(&header_bytes)
}

/// Result of opening a range.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RangeRead {
    /// Plaintext bytes for the requested range.
    pub plaintext: Vec<u8>,
    /// Ciphertext byte offset that had to be fetched (chunk-aligned).
    pub cipher_offset: u64,
    /// Ciphertext bytes fetched (chunk-aligned).
    pub cipher_len: u64,
}

/// Open `[offset, offset+len)` of a sealed object with `material`.
///
/// Only the records that overlap the range are decrypted, which is the whole
/// point of the format: on device this maps to a small Telegram range request
/// instead of downloading the file.
///
/// Contract:
/// * `offset > plaintext_size` is an **error** (HTTP 416 territory) — a client
///   asking past EOF is confused about the object and should be told so, not
///   handed an empty body.
/// * `offset + len` past EOF is **clamped**: the tail is a legal, short read,
///   which is what a browser does when the last range request overshoots.
pub fn open_range(
    blob: &[u8],
    material: &KeyMaterial,
    offset: u64,
    len: u64,
) -> CoreResult<RangeRead> {
    let (header_bytes, _) = split_blob(blob)?;
    let header = ObjectHeader::from_bytes(&header_bytes)?;
    let content_key = open_content_key(&header, material)?;
    open_range_with(&header, &header_bytes, blob, &content_key, offset, len)
}

/// Open a range with a **content key** already in hand.
///
/// Needed by recovery: a bundle hands back the content key, and the object's
/// own slots no longer accept anything the caller has. Wrapping such a key in
/// `KeyMaterial` would send `open_range` back through slot lookup and fail —
/// which is exactly the bug the recovery test caught.
pub fn open_range_with_key(
    blob: &[u8],
    content_key: &Key32,
    offset: u64,
    len: u64,
) -> CoreResult<RangeRead> {
    let (header_bytes, _) = split_blob(blob)?;
    let header = ObjectHeader::from_bytes(&header_bytes)?;
    open_range_with(&header, &header_bytes, blob, content_key, offset, len)
}

/// [`open_range`] with the header and content key already in hand.
///
/// The cursor uses this so a per-window read does not reparse the header or
/// re-derive the key.
fn open_range_with(
    header: &ObjectHeader,
    header_bytes: &[u8],
    blob: &[u8],
    content_key: &Key32,
    offset: u64,
    len: u64,
) -> CoreResult<RangeRead> {
    if offset > header.plaintext_size {
        return Err(CoreError::InvalidArgument("offset past end of file".into()));
    }
    let len = len.min(header.plaintext_size - offset);
    if len == 0 {
        return Ok(RangeRead {
            plaintext: Vec::new(),
            cipher_offset: 0,
            cipher_len: 0,
        });
    }
    let (_, records) = split_blob(blob)?;
    let prefix = nonce_prefix(header)?;
    let hash = header_hash(header_bytes);
    let layout = RecordLayout::new(header, header_bytes.len())?;
    let range = header.sizing()?.map_plaintext_range(offset, len)?;

    let first_record = layout.record_offset(range.first_chunk) - layout.data_offset;
    let mut out = Vec::with_capacity(len as usize);
    for chunk in 0..range.chunk_count {
        let index = range.first_chunk + chunk;
        let record_plaintext = layout.record_plaintext_len(header, index)? as usize;
        let start = (layout.record_offset(index) - layout.data_offset) as usize;
        let end = start + record_plaintext + TAG_LEN;
        if end > records.len() {
            return Err(CoreError::InvalidArgument(
                "blob truncated before the requested record".into(),
            ));
        }
        let plaintext = crate::decrypt_record(
            content_key,
            &prefix,
            AadMode::HeaderBound,
            &hash,
            index,
            &records[start..end],
        )?;
        let skip = if chunk == 0 {
            range.plaintext_skip as usize
        } else {
            0
        };
        let take = (len as usize - out.len()).min(plaintext.len().saturating_sub(skip));
        out.extend_from_slice(&plaintext[skip..skip + take]);
    }
    if out.len() as u64 != len {
        return Err(CoreError::Integrity(format!(
            "decrypted {} bytes for a {len}-byte range",
            out.len()
        )));
    }

    // Exact span of the records we touched. `CipherRange::cipher_len` is the
    // *reserved* window (a full record per chunk); the last record of a file
    // is shorter, and a caller should not fetch bytes that do not exist.
    let last_index = range.first_chunk + range.chunk_count - 1;
    let last_plaintext = layout.record_plaintext_len(header, last_index)?;
    let last_record = layout.record_offset(last_index) - layout.data_offset;
    let cipher_len = last_record + last_plaintext + TAG_LEN as u64 - first_record;

    Ok(RangeRead {
        plaintext: out,
        cipher_offset: layout.data_offset + first_record,
        cipher_len,
    })
}

/// A forward-only reader over a sealed object.
///
/// The streaming server keeps one of these per client and serves 64 KiB
/// windows from it; `seal`/`open_range` are for whole-part and test use.
///
/// It caches the *parsed header* and the content key, because re-deriving the
/// key per window would be the one expensive step. Records are not cached: a
/// window that starts mid-record re-decrypts that record, which is correct and
/// costs at most one extra chunk.
pub struct DecryptCursor<'a> {
    blob: &'a [u8],
    header: ObjectHeader,
    header_bytes: Vec<u8>,
    layout: RecordLayout,
    key: Key32,
    /// Byte offset of the first record inside `blob`.
    records_offset: u64,
    position: u64,
}

impl<'a> DecryptCursor<'a> {
    /// Build a cursor. Parses and validates the header; needs no secret slot
    /// search beyond [`open_content_key`].
    pub fn new(blob: &'a [u8], key: Key32) -> CoreResult<Self> {
        let (header_bytes, _) = split_blob(blob)?;
        let header = ObjectHeader::from_bytes(&header_bytes)?;
        let layout = RecordLayout::new(&header, header_bytes.len())?;
        let records_offset = layout.data_offset;
        // Validate the nonce prefix / tag length now: a header that passes
        // `validate` but cannot produce a nonce should fail at construction,
        // not on the first read.
        let _ = nonce_prefix(&header)?;
        Ok(Self {
            blob,
            header,
            header_bytes,
            layout,
            key,
            records_offset,
            position: 0,
        })
    }

    /// Plaintext size of the object.
    pub fn len(&self) -> u64 {
        self.header.plaintext_size
    }

    /// True for a zero-byte object.
    pub fn is_empty(&self) -> bool {
        self.header.plaintext_size == 0
    }

    /// Current plaintext position.
    pub fn position(&self) -> u64 {
        self.position
    }

    /// Move the cursor. Seeking past EOF is allowed and makes the next read
    /// return `None`, which is what a caller looping on EOF expects.
    pub fn seek(&mut self, offset: u64) {
        self.position = offset;
    }

    /// Decrypt at most `max_bytes` from the current position and advance.
    ///
    /// `None` means EOF. Whole records are decrypted and sliced, so no secret
    /// is ever released without its tag being checked.
    pub fn next_window(&mut self, max_bytes: usize) -> CoreResult<Option<Vec<u8>>> {
        if self.position >= self.header.plaintext_size || max_bytes == 0 {
            return Ok(None);
        }
        let remaining = self.header.plaintext_size - self.position;
        let want = remaining.min(max_bytes as u64);
        let read = open_range_with(
            &self.header,
            &self.header_bytes,
            self.blob,
            &self.key,
            self.position,
            want,
        )?;
        self.position += read.plaintext.len() as u64;
        Ok(Some(read.plaintext))
    }

    /// Header this cursor parsed (public metadata only).
    pub fn header(&self) -> &ObjectHeader {
        &self.header
    }

    /// Record offsets, for a caller that wants to plan a fetch burst.
    pub fn record_offsets(&self) -> CoreResult<Vec<u64>> {
        crate::iter_record_offsets(&self.layout, &self.header).map(|offsets| {
            offsets
                .into_iter()
                .map(|offset| offset - self.records_offset)
                .collect()
        })
    }
}

/// Try every slot with every supplied secret and return the content key.
///
/// Wrong secrets are skipped; a slot that authenticates but holds a key that
/// does not decrypt record 0 will fail later at the record level, which is the
/// correct place for that error.
pub fn open_content_key(header: &ObjectHeader, material: &KeyMaterial) -> CoreResult<Key32> {
    let mut last: Option<CoreError> = None;
    for slot in &header.slots {
        let matches = matches!(
            (slot.kind, material),
            (crate::SlotKind::Vault, KeyMaterial::Vault(_))
                | (crate::SlotKind::Passphrase, KeyMaterial::Passphrase(_))
        );
        if !matches {
            continue;
        }
        match unwrap_content_key(slot, material) {
            Ok(key) => return Ok(key),
            Err(e) => last = Some(e),
        }
    }
    Err(last.unwrap_or_else(|| {
        CoreError::InvalidArgument("no slot in this object accepts that secret".into())
    }))
}

/// Decrypt the whole object and verify the stored SHA-256.
///
/// Range reads deliberately skip the digest check (they never see the whole
/// file); a full read is where the digest is meaningful.
pub fn open_all(blob: &[u8], material: &KeyMaterial) -> CoreResult<(Vec<u8>, String, String)> {
    let header = open_header(blob)?;
    let read = open_range(blob, material, 0, header.plaintext_size)?;
    let digest = sha256_hex(&read.plaintext);
    if digest != header.plaintext_sha256 {
        return Err(CoreError::Integrity(
            "plaintext digest mismatch after decryption".into(),
        ));
    }
    let name = open_name(&header, material)?;
    Ok((
        read.plaintext,
        name,
        header.mime.clone().unwrap_or_default(),
    ))
}

/// Recover the file name.
pub fn open_name(header: &ObjectHeader, material: &KeyMaterial) -> CoreResult<String> {
    match &header.name {
        NameProtection::Plain { name } => Ok(name.clone()),
        NameProtection::Sealed { cipher_b64 } => {
            let cipher = crate::base64_decode(cipher_b64)?;
            let key = open_content_key(header, material)?;
            let prefix = nonce_prefix(header)?;
            let bytes = xor_keystream(&key, &prefix, &cipher)?;
            String::from_utf8(bytes)
                .map_err(|_| CoreError::Integrity("decrypted name is not valid UTF-8".into()))
        }
    }
}

/// Reject a chunk size the container cannot represent.
///
/// Public because the streaming sealer in [`crate::seal_file`] validates the same
/// value and must not have its own copy that can drift.
pub fn validate_chunk_size(chunk_size: u32) -> CoreResult<()> {
    if !(crate::MIN_CHUNK_SIZE..=crate::MAX_CHUNK_SIZE).contains(&chunk_size) {
        return Err(CoreError::InvalidArgument(format!(
            "chunk_size {chunk_size} outside {}..={}",
            crate::MIN_CHUNK_SIZE,
            crate::MAX_CHUNK_SIZE
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn vault() -> KeyMaterial {
        KeyMaterial::Vault(Key32::from_bytes([0x11u8; 32]))
    }

    fn seal_with(plaintext: &[u8], chunk: u32) -> SealedObject {
        seal(SealRequest {
            plaintext,
            name: "reports/q4.xlsx",
            mime: Some("application/vnd.ms-excel"),
            chunk_size: Some(chunk),
            key_material: vec![vault()],
        })
        .expect("seal")
    }

    #[test]
    fn a_full_round_trip_recovers_bytes_name_and_mime() {
        let plaintext = b"the quick brown fox jumps over the lazy dog".repeat(50);
        let sealed = seal_with(&plaintext, 64 * 1024);
        let (bytes, name, mime) = open_all(&sealed.blob, &vault()).unwrap();
        assert_eq!(bytes, plaintext);
        assert_eq!(name, "reports/q4.xlsx");
        assert_eq!(mime, "application/vnd.ms-excel");
    }

    #[test]
    fn the_name_is_not_readable_without_a_key_but_the_header_still_parses() {
        let sealed = seal_with(b"payload", 64 * 1024);
        // The header is public: anyone can learn the chunk size and slot count.
        let header = open_header(&sealed.blob).unwrap();
        assert_eq!(header.chunk_size, 64 * 1024);
        assert_eq!(header.slots.len(), 1);
        // But not the name.
        let raw = String::from_utf8_lossy(&sealed.blob[..200]).to_string();
        assert!(
            !raw.contains("q4.xlsx"),
            "name leaked into the header: {raw}"
        );
        // And a wrong key cannot recover it.
        let wrong = KeyMaterial::Vault(Key32::from_bytes([0x22u8; 32]));
        assert!(open_name(&header, &wrong).is_err());
    }

    #[test]
    fn chunk_size_boundaries_round_trip_exactly() {
        let chunk = 64 * 1024usize;
        for size in [
            0usize,
            1,
            chunk - 1,
            chunk,
            chunk + 1,
            3 * chunk,
            3 * chunk + 7,
        ] {
            let plaintext: Vec<u8> = (0..size).map(|i| (i % 251) as u8).collect();
            let sealed = seal_with(&plaintext, chunk as u32);
            let (bytes, _, _) = open_all(&sealed.blob, &vault()).unwrap();
            assert_eq!(bytes, plaintext, "size {size} must round-trip");
        }
    }

    #[test]
    fn two_objects_with_the_same_plaintext_differ_on_the_wire() {
        let a = seal_with(b"same content", 64 * 1024);
        let b = seal_with(b"same content", 64 * 1024);
        assert_ne!(a.blob, b.blob, "random content key + nonce per object");
        // Yet both open, because each carries its own wrapped key.
        assert_eq!(open_all(&a.blob, &vault()).unwrap().0, b"same content");
        assert_eq!(open_all(&b.blob, &vault()).unwrap().0, b"same content");
    }

    #[test]
    fn a_passphrase_slot_is_an_independent_way_in() {
        let sealed = seal(SealRequest {
            plaintext: b"shared file",
            name: "shared.bin",
            mime: None,
            chunk_size: Some(64 * 1024),
            key_material: vec![
                vault(),
                KeyMaterial::Passphrase("a long enough passphrase".into()),
            ],
        })
        .unwrap();
        assert_eq!(sealed.header.slots.len(), 2);
        // Vault opens it…
        assert_eq!(open_all(&sealed.blob, &vault()).unwrap().0, b"shared file");
        // …and so does the passphrase.
        let by_pass = KeyMaterial::Passphrase("a long enough passphrase".into());
        assert_eq!(open_all(&sealed.blob, &by_pass).unwrap().0, b"shared file");
        // A wrong passphrase does not.
        let wrong = KeyMaterial::Passphrase("nope nope nope nope".into());
        assert!(open_all(&sealed.blob, &wrong).is_err());
    }

    #[test]
    fn too_many_or_too_few_slots_are_refused() {
        let none = seal(SealRequest {
            plaintext: b"x",
            name: "x",
            mime: None,
            chunk_size: None,
            key_material: vec![],
        });
        assert!(none.is_err());

        let many = seal(SealRequest {
            plaintext: b"x",
            name: "x",
            mime: None,
            chunk_size: None,
            key_material: (0..9)
                .map(|i| KeyMaterial::Vault(Key32::from_bytes([i as u8; 32])))
                .collect(),
        });
        assert!(many.is_err());
    }

    #[test]
    fn truncating_or_corrupting_the_blob_fails_closed() {
        let plaintext = vec![0x5Au8; 200 * 1024];
        let sealed = seal_with(&plaintext, 64 * 1024);
        let blob = &sealed.blob;

        // Cut off the last record.
        let cut = &blob[..blob.len() - 100];
        assert!(open_all(cut, &vault()).is_err());

        // Flip a bit inside the record area.
        let mut broken = blob.clone();
        let last = broken.len() - 3;
        broken[last] ^= 0x80;
        assert!(open_all(&broken, &vault()).is_err());

        // Tamper with the header length prefix.
        let mut bad_len = blob.clone();
        bad_len[0] = 0xFF;
        assert!(open_header(&bad_len).is_err());
    }

    #[test]
    fn a_header_edit_breaks_every_record_instead_of_desynchronising() {
        let sealed = seal_with(&[1u8; 100 * 1024], 64 * 1024);
        let mut blob = sealed.blob.clone();
        // Find the chunk size digits in the JSON header and change one.
        let header_len = u32::from_le_bytes([blob[0], blob[1], blob[2], blob[3]]) as usize;
        let header = String::from_utf8(blob[4..4 + header_len].to_vec()).unwrap();
        let mutated = header.replacen("\"chunk_size\":65536", "\"chunk_size\":131072", 1);
        assert_ne!(mutated, header, "test needs the literal to be present");
        let new_bytes = mutated.into_bytes();
        let mut rebuilt = Vec::new();
        rebuilt.extend_from_slice(&(new_bytes.len() as u32).to_le_bytes());
        rebuilt.extend_from_slice(&new_bytes);
        rebuilt.extend_from_slice(&blob[4 + header_len..]);
        blob = rebuilt;
        let err = open_all(&blob, &vault());
        assert!(err.is_err(), "a mutated header must not decrypt");
    }

    #[test]
    fn a_content_key_opens_the_object_without_going_through_its_slots() {
        let sealed = seal_with(b"recovered payload", 64 * 1024);
        let header = open_header(&sealed.blob).unwrap();
        let key = open_content_key(&header, &vault()).unwrap();
        // Deliberately pass no KeyMaterial at all: only the raw content key.
        let read = open_range_with_key(&sealed.blob, &key, 0, 17).unwrap();
        assert_eq!(read.plaintext, b"recovered payload");
        // A different key still fails, so this is not a bypass.
        let wrong = Key32::from_bytes([0x99u8; 32]);
        assert!(open_range_with_key(&sealed.blob, &wrong, 0, 17).is_err());
    }

    #[test]
    fn a_read_past_eof_errors_and_an_overshooting_read_is_clamped() {
        let sealed = seal_with(b"0123456789", 64 * 1024);
        let past = open_range(&sealed.blob, &vault(), 20, 5);
        assert!(past.is_err(), "offset past EOF must not look like success");

        let at_eof = open_range(&sealed.blob, &vault(), 10, 5).unwrap();
        assert!(
            at_eof.plaintext.is_empty(),
            "a zero-byte read at EOF is legal"
        );

        let over = open_range(&sealed.blob, &vault(), 8, 100).unwrap();
        assert_eq!(over.plaintext, b"89");
        let zero = open_range(&sealed.blob, &vault(), 4, 0).unwrap();
        assert!(zero.plaintext.is_empty());
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(48))]

        /// Random ranges must return exactly the plaintext slice, and the
        /// ciphertext window must cover every record that touches the range.
        #[test]
        fn random_ranges_match_the_plaintext_slice(
            data in proptest::collection::vec(any::<u8>(), 0..200_000usize),
            offset in 0u64..200_000,
            len in 0u64..200_000,
        ) {
            // An offset past EOF is a *typed error* (tested separately), so it
            // is out of scope for this equality property.
            prop_assume!(offset <= data.len() as u64);
            let sealed = seal_with(&data, 64 * 1024);
            let read = open_range(&sealed.blob, &vault(), offset, len).unwrap();
            let begin = (offset as usize).min(data.len());
            let end = (begin + len as usize).min(data.len());
            prop_assert_eq!(&read.plaintext, &data[begin..end]);

            if !read.plaintext.is_empty() {
                // The fetched ciphertext window must contain every record the
                // plaintext came from: first record starts at or before it.
                let chunk = 64 * 1024u64;
                let first = offset / chunk * (chunk + TAG_LEN as u64);
                let header_len = u32::from_le_bytes([
                    sealed.blob[0],
                    sealed.blob[1],
                    sealed.blob[2],
                    sealed.blob[3],
                ]) as u64;
                prop_assert_eq!(read.cipher_offset, 4 + header_len + first);
                // The reported window must exist inside the blob.
                prop_assert!(read.cipher_offset + read.cipher_len <= sealed.blob.len() as u64);
            }
        }
    }
}

#[cfg(test)]
mod cursor_tests {
    use super::*;

    fn vault() -> KeyMaterial {
        KeyMaterial::Vault(Key32::from_bytes([0x33u8; 32]))
    }

    fn sealed(len: usize) -> SealedObject {
        let data: Vec<u8> = (0..len).map(|i| (i % 256) as u8).collect();
        seal(SealRequest {
            plaintext: &data,
            name: "d.bin",
            mime: None,
            chunk_size: Some(64 * 1024),
            key_material: vec![vault()],
        })
        .unwrap()
    }

    #[test]
    fn a_64k_read_cursor_reassembles_the_file() {
        // This is what the streaming server does: it owns a small buffer and
        // asks for the next window; it must never need the whole blob.
        let object = sealed(300 * 1024 + 123);
        let header = open_header(&object.blob).unwrap();
        let key = open_content_key(&header, &vault()).unwrap();
        let mut cursor = DecryptCursor::new(&object.blob, key).unwrap();
        let mut out = Vec::new();
        while let Some(bytes) = cursor.next_window(64 * 1024).unwrap() {
            assert!(bytes.len() <= 64 * 1024);
            out.extend_from_slice(&bytes);
        }
        assert_eq!(out.len() as u64, header.plaintext_size);
        assert_eq!(sha256_hex(&out), header.plaintext_sha256);
    }

    #[test]
    fn seeking_moves_the_cursor_and_the_next_window_follows() {
        let object = sealed(200 * 1024);
        let header = open_header(&object.blob).unwrap();
        let key = open_content_key(&header, &vault()).unwrap();
        let mut cursor = DecryptCursor::new(&object.blob, key).unwrap();
        cursor.seek(150_000);
        let window = cursor.next_window(10_000).unwrap().unwrap();
        assert_eq!(window.len(), 10_000);
        assert_eq!(window[0], (150_000 % 256) as u8);
        let object_len = 200 * 1024u64;
        cursor.seek(object_len - 1_000);
        let tail = cursor.next_window(usize::MAX).unwrap().unwrap();
        assert_eq!(tail.len() as u64, 1_000);
        assert_eq!(tail.last().copied(), Some(((object_len - 1) % 256) as u8));
        assert!(cursor.next_window(1024).unwrap().is_none());
    }
}
