//! HTTP `Range` header parsing (RFC 7233, single-range subset).
//!
//! Media players are unforgiving: a server that answers `206` with the wrong
//! `Content-Range`, or a `416` when it should have served a suffix range, makes
//! seeking fail in ways that look like file corruption to the user. So the
//! parser is explicit about the three outcomes that matter and unit-tested
//! against the awkward cases:
//!
//! * [`RangeOutcome::None`] — no header, or a header we deliberately ignore
//!   (multi-range, garbage). The response is `200` with the whole entity,
//!   which RFC 7233 §3.1 explicitly permits.
//! * [`RangeOutcome::Satisfiable`] — a single resolved `start..=end`.
//! * [`RangeOutcome::Unsatisfiable`] — the client asked beyond the entity. The
//!   response is `416` with `Content-Range: bytes */<len>`, which is the only
//!   way a player learns the real size after a stale seek.
//!
//! Deliberately not supported: `multipart/byteranges`. Ignoring it is legal and
//! cheaper than assembling a body nobody asks a mobile media player for.

/// A resolved byte range, inclusive on both ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ByteRange {
    pub start: u64,
    /// Inclusive, as HTTP spells ranges.
    pub end: u64,
}

impl ByteRange {
    /// Number of bytes in the range.
    pub fn len(&self) -> u64 {
        self.end - self.start + 1
    }

    /// True for a range of zero bytes (impossible once resolved; kept so the
    /// clippy `len_without_is_empty` lint has an answer).
    pub fn is_empty(&self) -> bool {
        false
    }

    /// `bytes start-end/len` for a `206` response.
    pub fn content_range(&self, total: u64) -> String {
        format!("bytes {}-{}/{}", self.start, self.end, total)
    }
}

/// What the `Range` header asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RangeOutcome {
    /// Serve the whole entity (`200`).
    None,
    /// Serve exactly this slice (`206`).
    Satisfiable(ByteRange),
    /// Refuse with `416`; `total` goes in `Content-Range: bytes */total`.
    Unsatisfiable,
}

/// Parse a `Range` header value against an entity of `len` bytes.
///
/// `len` may be 0; any non-suffix range is then unsatisfiable, and a suffix
/// range on an empty entity is unsatisfiable too (there is nothing to count
/// back from).
pub fn parse_range(value: &str, len: u64) -> RangeOutcome {
    let value = value.trim();
    let Some((unit, spec)) = value.split_once('=') else {
        return RangeOutcome::None;
    };
    if !unit.trim().eq_ignore_ascii_case("bytes") {
        return RangeOutcome::None;
    }
    // Multi-range: ignore per RFC (we would have to build multipart bodies).
    if spec.contains(',') {
        return RangeOutcome::None;
    }
    let spec = spec.trim();
    let Some((first, last)) = spec.split_once('-') else {
        return RangeOutcome::None;
    };
    let first = first.trim();
    let last = last.trim();

    // "-N": the final N bytes.
    if first.is_empty() {
        let Ok(suffix) = last.parse::<u64>() else {
            return RangeOutcome::None;
        };
        if suffix == 0 || len == 0 {
            return RangeOutcome::Unsatisfiable;
        }
        let start = len.saturating_sub(suffix);
        return RangeOutcome::Satisfiable(ByteRange {
            start,
            end: len - 1,
        });
    }

    let Ok(start) = first.parse::<u64>() else {
        return RangeOutcome::None;
    };
    if start >= len {
        return RangeOutcome::Unsatisfiable;
    }

    // "N-" means "from N to the end".
    if last.is_empty() {
        return RangeOutcome::Satisfiable(ByteRange {
            start,
            end: len - 1,
        });
    }

    let Ok(end) = last.parse::<u64>() else {
        return RangeOutcome::None;
    };
    if end < start {
        // "bytes=5-3" is syntactically valid but unsatisfiable.
        return RangeOutcome::Unsatisfiable;
    }
    RangeOutcome::Satisfiable(ByteRange {
        start,
        end: end.min(len - 1),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok(value: &str, len: u64) -> ByteRange {
        match parse_range(value, len) {
            RangeOutcome::Satisfiable(r) => r,
            other => panic!("{value:?} against {len}: expected satisfiable, got {other:?}"),
        }
    }

    #[test]
    fn a_normal_window_is_returned_verbatim() {
        let r = ok("bytes=0-99", 1000);
        assert_eq!((r.start, r.end), (0, 99));
        assert_eq!(r.len(), 100);
        assert_eq!(r.content_range(1000), "bytes 0-99/1000");
    }

    #[test]
    fn an_open_ended_range_runs_to_the_last_byte() {
        let r = ok("bytes=900-", 1000);
        assert_eq!((r.start, r.end), (900, 999));
        // A range starting at the final byte is legal and yields one byte.
        let r = ok("bytes=999-", 1000);
        assert_eq!((r.start, r.end), (999, 999));
    }

    #[test]
    fn an_end_past_the_entity_is_clamped_not_rejected() {
        // Players routinely request a fixed-size window at the end of a file.
        let r = ok("bytes=990-5000", 1000);
        assert_eq!((r.start, r.end), (990, 999));
    }

    #[test]
    fn a_suffix_range_counts_back_from_the_end() {
        let r = ok("bytes=-100", 1000);
        assert_eq!((r.start, r.end), (900, 999));
        // A suffix longer than the file means the whole file.
        let r = ok("bytes=-5000", 1000);
        assert_eq!((r.start, r.end), (0, 999));
    }

    #[test]
    fn a_start_past_the_entity_is_unsatisfiable() {
        assert_eq!(
            parse_range("bytes=1000-", 1000),
            RangeOutcome::Unsatisfiable
        );
        assert_eq!(
            parse_range("bytes=1000-1010", 1000),
            RangeOutcome::Unsatisfiable
        );
    }

    #[test]
    fn an_inverted_or_empty_suffix_is_unsatisfiable() {
        assert_eq!(parse_range("bytes=5-3", 1000), RangeOutcome::Unsatisfiable);
        assert_eq!(parse_range("bytes=-0", 1000), RangeOutcome::Unsatisfiable);
    }

    #[test]
    fn an_empty_entity_accepts_no_range_but_reports_the_real_size() {
        assert_eq!(parse_range("bytes=0-", 0), RangeOutcome::Unsatisfiable);
        assert_eq!(parse_range("bytes=-10", 0), RangeOutcome::Unsatisfiable);
        assert_eq!(parse_range("bytes=0-0", 0), RangeOutcome::Unsatisfiable);
    }

    #[test]
    fn the_header_is_case_insensitive_and_tolerates_spaces() {
        assert_eq!(ok("BYTES=0-9", 100).start, 0);
        assert_eq!(ok("bytes = 0 - 9", 100).end, 9);
        assert_eq!(ok("  bytes=0-9  ", 100).end, 9);
    }

    #[test]
    fn garbage_is_ignored_rather_than_answered_with_416() {
        // Ignoring is explicitly allowed and is the friendlier behaviour: the
        // client gets a full 200 instead of an error it may not handle.
        for value in [
            "bytes=",
            "bytes=abc",
            "bytes=1-abc",
            "items=0-9",
            "bytes",
            "",
            "bytes=--5",
            "bytes=1-2-3",
        ] {
            assert_eq!(parse_range(value, 1000), RangeOutcome::None, "{value:?}");
        }
    }

    #[test]
    fn multi_range_is_ignored_not_half_served() {
        // Serving only the first range would silently truncate a client that
        // expected several; a full 200 is unambiguous.
        assert_eq!(parse_range("bytes=0-9,20-29", 1000), RangeOutcome::None);
    }

    #[test]
    fn u64_max_style_values_do_not_overflow() {
        assert_eq!(ok("bytes=0-18446744073709551615", 1000).end, 999);
        assert_eq!(
            parse_range("bytes=18446744073709551615-", 1000),
            RangeOutcome::Unsatisfiable
        );
        let r = ok("bytes=-18446744073709551615", 1000);
        assert_eq!((r.start, r.end), (0, 999));
    }
}
