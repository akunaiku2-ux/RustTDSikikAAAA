//! Local index: hybrid logical clock, operation log, last-writer-wins state.
//!
//! Spec: `docs/SYNC_SPEC.md §A`. This crate is deliberately pure: no SQLite,
//! no network, no clock of its own. The clock is injected, ops are plain data,
//! and [`IndexState`] is a value you can serialize, diff and rebuild.
//!
//! Split:
//! * [`hlc`] — monotonic, causally consistent timestamps.
//! * [`oplog`] — `Op` (validated wire input), `IndexState` (replayed view),
//!   field-level LWW, tombstones, conflict reports.
//!
//! What is *not* here yet (tracked in `docs/STATUS.md`): persistence of the
//! log to `tg-store`, fsck against the channel, and the merge UI.

#![forbid(unsafe_code)]

pub mod hlc;
pub mod oplog;

pub use hlc::{Hlc, HlcClock, HlcError, PhysicalClock};
pub use oplog::{Conflict, Field, FieldValue, FileEntry, IndexState, Op, OpError, OpKind};

/// Crate name marker for diagnostics.
pub const CRATE_NAME: &str = "tg-index";

#[cfg(test)]
mod tests {
    use super::*;
    use tg_core_types::FileId;

    #[test]
    fn crate_name_is_set() {
        assert_eq!(CRATE_NAME, "tg-index");
    }

    /// The whole sync loop in one test: two devices, concurrent edits, a
    /// delete, then a merge that must converge without losing a survivor.
    #[test]
    fn two_devices_merge_to_the_same_library() {
        let clock_a = hlc::HlcClock::new(0xA, hlc::ManualClock::new(1_000));
        let clock_b = hlc::HlcClock::new(0xB, hlc::ManualClock::new(980));
        let (mut ca, mut cb) = (clock_a, clock_b);
        let file = FileId::from_bytes([1; 16]);

        let mut log = Vec::new();
        log.push(
            Op::create(
                ca.tick().unwrap(),
                file,
                "report.pdf",
                "root",
                "application/pdf",
            )
            .unwrap(),
        );
        // Both devices rename concurrently.
        log.push(Op::rename(cb.tick().unwrap(), file, "laporan.pdf").unwrap());
        log.push(Op::rename(ca.tick().unwrap(), file, "report-final.pdf").unwrap());
        // Device B moves it; A tags it. Different fields: both survive.
        log.push(Op::move_to(cb.tick().unwrap(), file, "docs").unwrap());
        log.push(Op::tag(ca.tick().unwrap(), file, &["important"]).unwrap());

        let mut a = IndexState::new();
        let mut b = IndexState::new();
        let mut shuffled = log.clone();
        shuffled.reverse(); // B sees the log in reverse order
        a.apply_all(&log).unwrap();
        b.apply_all(&shuffled).unwrap();

        assert_eq!(a.entries, b.entries, "devices must converge");
        let entry = &a.entries[&file];
        assert_eq!(entry.parent(), Some("docs"), "the move must survive");
        assert_eq!(entry.tags(), vec!["important"], "the tag must survive");
        // One rename won, the other was reported — never silently dropped.
        assert!(entry.name().is_some());
        assert_eq!(a.conflicts.len(), 1);
    }
}
