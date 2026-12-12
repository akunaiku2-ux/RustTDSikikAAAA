//! Operation log and last-writer-wins state for the file index.
//!
//! Spec: `docs/SYNC_SPEC.md §A`. One [`Op`] per mutation, totally ordered by
//! [`Hlc`], replayed into a [`IndexState`].
//!
//! The rules that make this safe under concurrency:
//!
//! * **Field-level LWW, not file-level.** Two devices renaming different
//!   fields of the same file must not clobber each other; each field keeps the
//!   stamp of the op that last wrote it.
//! * **Tombstones win over concurrent edits.** A delete is not "absence", it
//!   is a state with a stamp, so an edit that happened *before* it (in HLC
//!   order) cannot resurrect the file. The spec chose delete-wins
//!   deliberately.
//! * **Replay is idempotent and order-independent for the final state.**
//!   Applying the same op twice does nothing the second time; applying a set
//!   of ops in any order converges to the same result. Both are property
//!   tested below, because a hand-written merge rule is exactly where these
//!   invariants quietly break.
//!
//! Conflicts are **reported**, never hidden: [`IndexState::conflicts`] lists
//! fields where two devices wrote the same field, so the UI can show
//! "renamed on two devices" instead of silently picking a winner.
//!
//! Honest limitation: the *state* is order-independent (property-tested), but
//! the *conflict list* is best-effort — it depends on what a device actually
//! saw and in which order. An op arriving after a newer write to the same
//! field is still reported; a `create` arriving late is not a conflict at all
//! (it only establishes initial values). Nothing is discarded silently in
//! either direction, but two devices may surface different conflict counts.

#![forbid(unsafe_code)]

use crate::hlc::Hlc;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use tg_core_types::FileId;

/// A mutable attribute of an indexed file. Each is versioned independently.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Field {
    /// Display name.
    Name,
    /// Parent folder id (opaque string; empty means root).
    Parent,
    /// MIME type.
    Mime,
    /// Free-form tags, stored as a sorted comma-joined list.
    Tags,
    /// Deleted flag (tombstone). Only `"1"` and `"0"` are meaningful.
    Deleted,
}

impl Field {
    /// Stable wire name.
    pub fn as_str(self) -> &'static str {
        match self {
            Field::Name => "name",
            Field::Parent => "parent",
            Field::Mime => "mime",
            Field::Tags => "tags",
            Field::Deleted => "deleted",
        }
    }

    /// Parse from a wire name.
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "name" => Field::Name,
            "parent" => Field::Parent,
            "mime" => Field::Mime,
            "tags" => Field::Tags,
            "deleted" => Field::Deleted,
            _ => return None,
        })
    }

    /// All fields, in a stable order (used by migrations and conflict scans).
    pub const ALL: [Field; 5] = [
        Field::Name,
        Field::Parent,
        Field::Mime,
        Field::Tags,
        Field::Deleted,
    ];
}

/// Operation kinds as they appear on the wire.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum OpKind {
    Create,
    Rename,
    Move,
    Tag,
    Delete,
}

impl OpKind {
    pub fn as_str(self) -> &'static str {
        match self {
            OpKind::Create => "create",
            OpKind::Rename => "rename",
            OpKind::Move => "move",
            OpKind::Tag => "tag",
            OpKind::Delete => "delete",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "create" => OpKind::Create,
            "rename" => OpKind::Rename,
            "move" => OpKind::Move,
            "tag" => OpKind::Tag,
            "delete" => OpKind::Delete,
            _ => return None,
        })
    }

    /// Fields this op kind is allowed to touch.
    pub fn fields(self) -> &'static [Field] {
        match self {
            OpKind::Create => &[Field::Name, Field::Parent, Field::Mime, Field::Tags],
            OpKind::Rename => &[Field::Name],
            OpKind::Move => &[Field::Parent],
            OpKind::Tag => &[Field::Tags],
            OpKind::Delete => &[Field::Deleted],
        }
    }
}

/// One mutation. `payload` keys must be wire names of `OpKind::fields()`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Op {
    pub hlc: Hlc,
    pub kind: OpKind,
    pub file: FileId,
    pub payload: BTreeMap<String, String>,
}

impl Op {
    /// Build an op, validating that every payload key is allowed for the kind.
    pub fn new(
        hlc: Hlc,
        kind: OpKind,
        file: FileId,
        payload: impl IntoIterator<Item = (Field, String)>,
    ) -> Result<Self, OpError> {
        let mut map = BTreeMap::new();
        for (field, value) in payload {
            if !kind.fields().contains(&field) {
                return Err(OpError::FieldNotAllowed { kind, field });
            }
            if let Some(existing) = map.insert(field.as_str().to_string(), value.clone()) {
                if existing != value {
                    return Err(OpError::DuplicateField(field));
                }
            }
        }
        Ok(Self {
            hlc,
            kind,
            file,
            payload: map,
        })
    }

    /// Convenience constructors.
    pub fn create(
        hlc: Hlc,
        file: FileId,
        name: &str,
        parent: &str,
        mime: &str,
    ) -> Result<Self, OpError> {
        Self::new(
            hlc,
            OpKind::Create,
            file,
            [
                (Field::Name, name.to_string()),
                (Field::Parent, parent.to_string()),
                (Field::Mime, mime.to_string()),
            ],
        )
    }

    pub fn rename(hlc: Hlc, file: FileId, name: &str) -> Result<Self, OpError> {
        Self::new(hlc, OpKind::Rename, file, [(Field::Name, name.to_string())])
    }

    pub fn move_to(hlc: Hlc, file: FileId, parent: &str) -> Result<Self, OpError> {
        Self::new(
            hlc,
            OpKind::Move,
            file,
            [(Field::Parent, parent.to_string())],
        )
    }

    pub fn tag(hlc: Hlc, file: FileId, tags: &[&str]) -> Result<Self, OpError> {
        let mut tags = tags.to_vec();
        tags.sort_unstable();
        tags.dedup();
        Self::new(hlc, OpKind::Tag, file, [(Field::Tags, tags.join(","))])
    }

    pub fn delete(hlc: Hlc, file: FileId) -> Result<Self, OpError> {
        Self::new(
            hlc,
            OpKind::Delete,
            file,
            [(Field::Deleted, "1".to_string())],
        )
    }

    /// Validate an op that came from another device (wire input is untrusted).
    pub fn validate(&self) -> Result<(), OpError> {
        if self.file.is_nil() {
            return Err(OpError::NilFileId);
        }
        if self.hlc.ms > crate::hlc::MAX_MS {
            return Err(OpError::HlcOutOfRange);
        }
        if self.payload.is_empty() {
            return Err(OpError::EmptyPayload);
        }
        for (key, value) in &self.payload {
            let field = Field::parse(key).ok_or_else(|| OpError::UnknownField(key.clone()))?;
            if !self.kind.fields().contains(&field) {
                return Err(OpError::FieldNotAllowed {
                    kind: self.kind,
                    field,
                });
            }
            if field == Field::Deleted && value != "0" && value != "1" {
                return Err(OpError::BadDeletedValue(value.clone()));
            }
        }
        Ok(())
    }
}

/// Validation failure for an op.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum OpError {
    #[error("op kind {kind:?} may not write field {field:?}")]
    FieldNotAllowed { kind: OpKind, field: Field },
    #[error("field {0:?} appears twice with different values")]
    DuplicateField(Field),
    #[error("file id must not be nil")]
    NilFileId,
    #[error("hlc is outside the 48-bit millisecond range")]
    HlcOutOfRange,
    #[error("op has an empty payload")]
    EmptyPayload,
    #[error("unknown payload field {0:?}")]
    UnknownField(String),
    #[error("deleted flag must be \"0\" or \"1\", got {0:?}")]
    BadDeletedValue(String),
}

/// A single field's committed value and the stamp that wrote it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FieldValue {
    pub value: String,
    pub stamp: Hlc,
    /// Op kind that produced this value. Needed to tell an *establishing*
    /// write (`create`) from an *update*: overwriting a create is ordinary
    /// editing, overwriting another device's update is a real conflict.
    pub kind: OpKind,
}

/// A conflict report: two writes to the same field. The loser is recorded so
/// the UI can surface it; nothing is silently discarded.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Conflict {
    pub file: FileId,
    pub field: Field,
    pub winner: Hlc,
    pub loser: Hlc,
    pub losing_value: String,
}

/// An indexed file: field-level values with their stamps.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileEntry {
    pub fields: BTreeMap<String, FieldValue>,
}

impl FileEntry {
    pub fn get(&self, field: Field) -> Option<&FieldValue> {
        self.fields.get(field.as_str())
    }

    /// The visible name, if any.
    pub fn name(&self) -> Option<&str> {
        self.get(Field::Name).map(|v| v.value.as_str())
    }

    pub fn parent(&self) -> Option<&str> {
        self.get(Field::Parent).map(|v| v.value.as_str())
    }

    pub fn tags(&self) -> Vec<&str> {
        self.get(Field::Tags)
            .map(|v| v.value.split(',').filter(|s| !s.is_empty()).collect())
            .unwrap_or_default()
    }

    /// True when a delete op has been applied.
    pub fn is_deleted(&self) -> bool {
        self.get(Field::Deleted).map(|v| v.value == "1") == Some(true)
    }
}

/// The replayed index.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexState {
    pub entries: BTreeMap<FileId, FileEntry>,
    /// Highest stamp applied so far (snapshot watermark / replay cursor).
    pub watermark: Option<Hlc>,
    /// Highest op stamp seen per device (migration and skew diagnostics).
    pub device_watermarks: BTreeMap<u64, Hlc>,
    /// Conflicts observed while replaying (newest last). Not persisted by the
    /// caller if it only wants the winning state.
    pub conflicts: Vec<Conflict>,
}

impl IndexState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Number of non-deleted files.
    pub fn live_count(&self) -> usize {
        self.entries.values().filter(|e| !e.is_deleted()).count()
    }

    /// Number of tombstones.
    pub fn tombstone_count(&self) -> usize {
        self.entries.values().filter(|e| e.is_deleted()).count()
    }

    /// Apply one op. Returns `true` if it changed the state.
    ///
    /// Idempotent: re-applying an identical op (same stamp, same value) is a
    /// no-op. A *later* stamp always wins for its field, regardless of arrival
    /// order, which is what makes replay order-independent.
    pub fn apply(&mut self, op: &Op) -> Result<bool, OpError> {
        op.validate()?;
        let mut changed = false;

        if let Some(watermark) = self.watermark {
            if op.hlc > watermark {
                self.watermark = Some(op.hlc);
            }
        } else {
            self.watermark = Some(op.hlc);
        }
        self.device_watermarks
            .entry(op.hlc.device)
            .and_modify(|w| {
                if op.hlc > *w {
                    *w = op.hlc;
                }
            })
            .or_insert(op.hlc);

        let entry = self.entries.entry(op.file).or_default();
        // A delete shadowing another device's update is reported too: the spec
        // chose delete-wins, so the discarded edit must at least be visible.
        let is_delete = op.kind == OpKind::Delete;
        let shadowed: Vec<(Field, Hlc, String)> = if is_delete {
            entry
                .fields
                .iter()
                .filter_map(|(k, v)| {
                    let field = Field::parse(k)?;
                    (field != Field::Deleted
                        && v.kind != OpKind::Create
                        && v.stamp.device != op.hlc.device
                        && v.stamp < op.hlc)
                        .then(|| (field, v.stamp, v.value.clone()))
                })
                .collect()
        } else {
            Vec::new()
        };
        for (field, loser, losing_value) in shadowed {
            self.conflicts.push(Conflict {
                file: op.file,
                field,
                winner: op.hlc,
                loser,
                losing_value,
            });
        }

        for (key, value) in &op.payload {
            let field = Field::parse(key).ok_or_else(|| OpError::UnknownField(key.clone()))?;
            match entry.fields.get_mut(key) {
                Some(current) if current.value == *value && current.stamp == op.hlc => {
                    // Duplicate application: nothing to do, but the watermark
                    // above still records that this op was seen.
                }
                Some(current) if op.hlc > current.stamp => {
                    if current.value != *value && current.kind != OpKind::Create {
                        self.conflicts.push(Conflict {
                            file: op.file,
                            field,
                            winner: op.hlc,
                            loser: current.stamp,
                            losing_value: current.value.clone(),
                        });
                    }
                    current.value = value.clone();
                    current.stamp = op.hlc;
                    current.kind = op.kind;
                    changed = true;
                }
                Some(current) => {
                    // An older write arrived late: the newer value stays. A
                    // cross-device *update* is reported; a late `create` is
                    // not a conflict — it only ever establishes initial values.
                    if current.value != *value
                        && current.stamp.device != op.hlc.device
                        && current.kind != OpKind::Create
                        && op.kind != OpKind::Create
                    {
                        self.conflicts.push(Conflict {
                            file: op.file,
                            field,
                            winner: current.stamp,
                            loser: op.hlc,
                            losing_value: value.clone(),
                        });
                    }
                }
                None => {
                    entry.fields.insert(
                        key.clone(),
                        FieldValue {
                            value: value.clone(),
                            stamp: op.hlc,
                            kind: op.kind,
                        },
                    );
                    changed = true;
                }
            }
        }

        // A file with no live fields at all is noise; keep it only if it has
        // content (a tombstone is content).
        if entry.fields.is_empty() {
            self.entries.remove(&op.file);
        }
        Ok(changed)
    }

    /// Apply a batch, returning how many ops changed the state.
    pub fn apply_all<'a>(
        &mut self,
        ops: impl IntoIterator<Item = &'a Op>,
    ) -> Result<usize, OpError> {
        let mut changed = 0;
        for op in ops {
            if self.apply(op)? {
                changed += 1;
            }
        }
        Ok(changed)
    }

    /// Ops from `ops` that are **not yet** covered by this state, in HLC order.
    /// This is the incremental-sync query ("what did I miss?").
    pub fn missing<'a>(&self, ops: &'a [Op]) -> Vec<&'a Op> {
        let watermark = self.watermark;
        let mut out: Vec<&Op> = ops
            .iter()
            .filter(|op| match watermark {
                Some(w) => op.hlc > w,
                None => true,
            })
            .collect();
        out.sort_by_key(|op| op.hlc);
        out
    }

    /// Prune conflicts older than `stamp` (called after the user acknowledges).
    pub fn prune_conflicts(&mut self, keep_after: Hlc) {
        self.conflicts.retain(|c| c.winner > keep_after);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hlc::Hlc;
    use std::collections::HashSet;

    fn fid(n: u8) -> FileId {
        FileId::from_bytes([n; 16])
    }

    fn stamp(ms: u64, counter: u16, device: u64) -> Hlc {
        Hlc {
            ms,
            counter,
            device,
        }
    }

    fn seed() -> u64 {
        0x9e37_79b9_7f4a_7c15
    }

    fn next_seed(s: u64) -> u64 {
        let mut x = s;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x
    }

    #[test]
    fn create_then_rename_keeps_other_fields() {
        let mut st = IndexState::new();
        let c = Op::create(stamp(1, 0, 1), fid(1), "a.txt", "root", "text/plain").unwrap();
        st.apply(&c).unwrap();
        st.apply(&Op::rename(stamp(2, 0, 1), fid(1), "b.txt").unwrap())
            .unwrap();
        let e = &st.entries[&fid(1)];
        assert_eq!(e.name(), Some("b.txt"));
        assert_eq!(e.parent(), Some("root"));
        assert_eq!(e.fields.len(), 3);
        assert_eq!(st.live_count(), 1);
    }

    #[test]
    fn reapplying_the_same_op_changes_nothing() {
        let mut st = IndexState::new();
        let op = Op::create(stamp(5, 1, 3), fid(2), "x", "root", "text/plain").unwrap();
        assert!(st.apply(&op).unwrap());
        let snapshot = st.clone();
        assert!(
            !st.apply(&op).unwrap(),
            "second application must be a no-op"
        );
        assert_eq!(st, snapshot);
        assert!(!st.apply(&op).unwrap());
    }

    #[test]
    fn delete_beats_a_concurrent_edit_and_the_edit_is_reported() {
        let mut st = IndexState::new();
        st.apply(&Op::create(stamp(1, 0, 1), fid(3), "a", "root", "text/plain").unwrap())
            .unwrap();
        // Device 1 renamed at ms 9, device 2 deleted at ms 10 — a genuine
        // race. Apply the rename first so the delete has something to shadow;
        // replaying in the other order is covered by the convergence test.
        st.apply(&Op::rename(stamp(9, 0, 1), fid(3), "late-rename").unwrap())
            .unwrap();
        st.apply(&Op::delete(stamp(10, 0, 2), fid(3)).unwrap())
            .unwrap();
        let e = &st.entries[&fid(3)];
        assert!(e.is_deleted(), "tombstone must win over an older edit");
        assert_eq!(
            e.name(),
            Some("late-rename"),
            "the older rename still lands on its own field"
        );
        assert_eq!(st.tombstone_count(), 1);
        // Delete-wins discarded the rename, so the report must name the
        // discarded side with its value, not just bump a counter.
        assert!(st
            .conflicts
            .iter()
            .any(|c| c.field == Field::Name && c.losing_value == "late-rename"));
    }

    #[test]
    fn concurrent_renames_on_two_devices_converge_with_a_conflict_report() {
        let a = Op::rename(stamp(100, 0, 1), fid(4), "from-a").unwrap();
        let b = Op::rename(stamp(100, 0, 2), fid(4), "from-b").unwrap();
        let mut one = IndexState::new();
        one.apply(&Op::create(stamp(1, 0, 1), fid(4), "orig", "root", "t").unwrap())
            .unwrap();
        one.apply(&a).unwrap();
        one.apply(&b).unwrap();
        let mut two = IndexState::new();
        two.apply(&Op::create(stamp(1, 0, 1), fid(4), "orig", "root", "t").unwrap())
            .unwrap();
        two.apply(&b).unwrap();
        two.apply(&a).unwrap();
        assert_eq!(one.entries, two.entries, "same op set must converge");
        assert_eq!(
            one.entries[&fid(4)].name(),
            Some("from-b"),
            "device 2 wins the tie"
        );
        assert!(
            !one.conflicts.is_empty(),
            "a real conflict must be reported"
        );
    }

    #[test]
    fn rename_and_move_from_different_devices_both_survive() {
        let mut st = IndexState::new();
        st.apply(&Op::create(stamp(1, 0, 1), fid(5), "a", "root", "t").unwrap())
            .unwrap();
        st.apply(&Op::rename(stamp(2, 0, 1), fid(5), "renamed").unwrap())
            .unwrap();
        st.apply(&Op::move_to(stamp(3, 0, 2), fid(5), "photos").unwrap())
            .unwrap();
        let e = &st.entries[&fid(5)];
        assert_eq!(e.name(), Some("renamed"));
        assert_eq!(e.parent(), Some("photos"));
        assert!(
            st.conflicts.is_empty(),
            "different fields are not a conflict"
        );
    }

    #[test]
    fn tags_are_sorted_deduped_and_replaced_wholesale() {
        let op = Op::tag(stamp(1, 0, 1), fid(6), &["b", "a", "b"]).unwrap();
        assert_eq!(op.payload["tags"], "a,b");
        let mut st = IndexState::new();
        st.apply(&op).unwrap();
        st.apply(&Op::tag(stamp(2, 0, 1), fid(6), &["c"]).unwrap())
            .unwrap();
        assert_eq!(st.entries[&fid(6)].tags(), vec!["c"]);
    }

    #[test]
    fn replay_of_any_shuffled_order_converges() {
        // Build a mixed op set from three devices, then replay in many orders.
        let ops = [
            Op::create(stamp(1, 0, 1), fid(9), "a", "root", "t").unwrap(),
            Op::rename(stamp(2, 0, 1), fid(9), "b").unwrap(),
            Op::move_to(stamp(2, 0, 2), fid(9), "dir").unwrap(),
            Op::tag(stamp(3, 0, 3), fid(9), &["x", "y"]).unwrap(),
            Op::rename(stamp(4, 0, 2), fid(9), "c").unwrap(),
            Op::delete(stamp(5, 0, 3), fid(9)).unwrap(),
            Op::create(stamp(1, 1, 2), fid(10), "other", "root", "t").unwrap(),
        ];

        let mut reference: Option<BTreeMap<FileId, FileEntry>> = None;
        let mut rng = seed();
        for _ in 0..64 {
            let mut order: Vec<usize> = (0..ops.len()).collect();
            // Fisher-Yates with the tiny PRNG.
            for i in (1..order.len()).rev() {
                rng = next_seed(rng);
                order.swap(i, (rng as usize) % (i + 1));
            }
            let mut st = IndexState::new();
            for i in &order {
                st.apply(&ops[*i]).unwrap();
            }
            match &reference {
                None => reference = Some(st.entries),
                Some(r) => assert_eq!(&st.entries, r, "replay order changed the result"),
            }
        }
    }

    #[test]
    fn shuffled_replay_keeps_watermarks_consistent() {
        let ops = [
            Op::create(stamp(1, 0, 1), fid(11), "a", "root", "t").unwrap(),
            Op::rename(stamp(7, 0, 2), fid(11), "b").unwrap(),
            Op::move_to(stamp(3, 0, 3), fid(11), "p").unwrap(),
        ];
        let mut st = IndexState::new();
        st.apply_all(ops.iter().rev()).unwrap();
        assert_eq!(st.watermark, Some(stamp(7, 0, 2)));
        assert_eq!(st.device_watermarks[&1], stamp(1, 0, 1));
        assert_eq!(st.device_watermarks[&3], stamp(3, 0, 3));
    }

    #[test]
    fn missing_returns_only_ops_after_the_watermark_in_order() {
        let ops = vec![
            Op::create(stamp(1, 0, 1), fid(12), "a", "r", "t").unwrap(),
            Op::rename(stamp(5, 0, 1), fid(12), "b").unwrap(),
            Op::rename(stamp(9, 0, 1), fid(12), "c").unwrap(),
        ];
        let mut st = IndexState::new();
        st.apply(&ops[0]).unwrap();
        st.apply(&ops[1]).unwrap();
        let miss = st.missing(&ops);
        assert_eq!(miss.len(), 1);
        assert_eq!(miss[0].hlc.ms, 9);
        // Applying them makes the cursor catch up.
        st.apply_all(miss).unwrap();
        assert!(st.missing(&ops).is_empty());
    }

    #[test]
    fn invalid_ops_are_rejected_before_touching_state() {
        let mut st = IndexState::new();
        // Rename op trying to write the parent field.
        let mut bad = Op::rename(stamp(1, 0, 1), fid(1), "x").unwrap();
        bad.payload.insert("parent".into(), "evil".into());
        assert!(matches!(
            st.apply(&bad),
            Err(OpError::FieldNotAllowed { .. })
        ));
        assert!(st.entries.is_empty());
        // Unknown payload key from an untrusted device.
        let mut weird = Op::rename(stamp(1, 0, 1), fid(1), "x").unwrap();
        weird.payload.insert("__proto__".into(), "x".into());
        assert_eq!(
            st.apply(&weird),
            Err(OpError::UnknownField("__proto__".into()))
        );
        // Nil file id.
        assert_eq!(
            st.apply(&Op::delete(stamp(1, 0, 1), FileId::nil()).unwrap()),
            Err(OpError::NilFileId)
        );
        // Deleted flag must be 0/1.
        let mut bad_flag = Op::delete(stamp(1, 0, 1), fid(1)).unwrap();
        bad_flag.payload.insert("deleted".into(), "yes".into());
        assert!(matches!(
            st.apply(&bad_flag),
            Err(OpError::BadDeletedValue(_))
        ));
    }

    #[test]
    fn op_construction_rejects_fields_the_kind_cannot_write() {
        assert!(matches!(
            Op::new(
                stamp(1, 0, 1),
                OpKind::Rename,
                fid(1),
                [(Field::Parent, "x".into())]
            ),
            Err(OpError::FieldNotAllowed { .. })
        ));
    }

    #[test]
    fn ops_round_trip_through_json() {
        let op = Op::create(stamp(42, 7, 9), fid(13), "n", "p", "m").unwrap();
        let json = serde_json::to_string(&op).unwrap();
        let back: Op = serde_json::from_str(&json).unwrap();
        assert_eq!(op, back);
        back.validate().unwrap();
    }

    #[test]
    fn state_round_trips_through_json() {
        let mut st = IndexState::new();
        st.apply(&Op::create(stamp(1, 0, 1), fid(14), "a", "root", "t").unwrap())
            .unwrap();
        let json = serde_json::to_string(&st).unwrap();
        let back: IndexState = serde_json::from_str(&json).unwrap();
        assert_eq!(st, back);
    }

    #[test]
    fn conflicts_can_be_acknowledged() {
        let mut st = IndexState::new();
        st.apply(&Op::create(stamp(1, 0, 1), fid(15), "a", "root", "t").unwrap())
            .unwrap();
        st.apply(&Op::rename(stamp(2, 0, 1), fid(15), "one").unwrap())
            .unwrap();
        st.apply(&Op::rename(stamp(3, 0, 2), fid(15), "two").unwrap())
            .unwrap();
        assert_eq!(st.conflicts.len(), 1);
        // Acknowledging up to the winning stamp clears it; anything newer stays.
        st.prune_conflicts(stamp(3, 0, 2));
        assert!(st.conflicts.is_empty());
    }

    #[test]
    fn deleted_files_are_counted_but_not_live() {
        let mut st = IndexState::new();
        st.apply(&Op::create(stamp(1, 0, 1), fid(16), "a", "root", "t").unwrap())
            .unwrap();
        st.apply(&Op::create(stamp(2, 0, 1), fid(17), "b", "root", "t").unwrap())
            .unwrap();
        st.apply(&Op::delete(stamp(3, 0, 1), fid(16)).unwrap())
            .unwrap();
        assert_eq!(st.live_count(), 1);
        assert_eq!(st.tombstone_count(), 1);
    }

    #[test]
    fn random_op_storms_converge_and_stay_idempotent() {
        // Mixed create/rename/move/tag/delete from 3 devices; replay twice in
        // shuffled order and compare against a sorted replay.
        let files: Vec<FileId> = (1..=5).map(fid).collect();
        let mut ops = Vec::new();
        let mut rng = seed();
        let mut ms = 0u64;
        for _ in 0..120 {
            rng = next_seed(rng);
            ms += rng % 3;
            let device = rng % 3 + 1;
            let file = files[(rng >> 8) as usize % files.len()];
            let h = stamp(ms, (rng % 5) as u16, device);
            let kind = rng % 5;
            let op = match kind {
                0 => Op::create(h, file, "n", "root", "t"),
                1 => Op::rename(h, file, "rn"),
                2 => Op::move_to(h, file, "mv"),
                3 => Op::tag(h, file, &["a", "b"]),
                _ => Op::delete(h, file),
            }
            .unwrap();
            ops.push(op);
        }

        let mut sorted = ops.clone();
        sorted.sort_by_key(|o| o.hlc);
        let mut base = IndexState::new();
        base.apply_all(&sorted).unwrap();

        for _ in 0..16 {
            let mut order = ops.clone();
            for i in (1..order.len()).rev() {
                rng = next_seed(rng);
                order.swap(i, rng as usize % (i + 1));
            }
            let mut st = IndexState::new();
            st.apply_all(&order).unwrap();
            assert_eq!(st.entries, base.entries, "op storm did not converge");
            // Idempotency: a second pass must change nothing.
            let before = st.clone();
            assert_eq!(st.apply_all(&ops).unwrap(), 0);
            assert_eq!(st.entries, before.entries);
        }
    }

    #[test]
    fn field_and_kind_wire_names_round_trip() {
        for f in Field::ALL {
            assert_eq!(Field::parse(f.as_str()), Some(f));
        }
        for k in [
            OpKind::Create,
            OpKind::Rename,
            OpKind::Move,
            OpKind::Tag,
            OpKind::Delete,
        ] {
            assert_eq!(OpKind::parse(k.as_str()), Some(k));
        }
        let names: HashSet<&str> = Field::ALL.iter().map(|f| f.as_str()).collect();
        assert_eq!(names.len(), Field::ALL.len(), "wire names must be unique");
    }
}
