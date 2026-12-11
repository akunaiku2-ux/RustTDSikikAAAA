# Sync Specification

Two independent sync problems, two separate designs.

## A. Index sync between devices (HLC + oplog)

Each device has a random `device_id`. Every mutation produces an op:

```json
{"hlc":"<48-bit ms>-<16-bit counter>-<device_id>","op_kind":"create|rename|move|delete|tag",
 "file_id":"uuid","payload":{...}}
```

- **HLC** = hybrid logical clock: `max(local_physical_ms, last_seen_hlc_ms)` plus
  a counter when physical time does not advance. Total order is
  `(hlc_ms, counter, device_id)`.
- **Conflict rule:** last-writer-wins **per field**, with tombstones for deletes.
  `delete` beats concurrent edits (documented); a concurrent rename+edit keeps
  the edit and renames to `name (konflik <device>)` — never silent loss.
- **Replay:** apply ops in HLC order; fields touched by a later op win.
- **Rebuild:** snapshot document + replay ops with `hlc > snapshot.hlc`.
- **fsck:** compare SQLite rows vs manifest/oplog; report orphan parts, missing
  parts, hash mismatches; offer recompute-from-channel.
- Tests: conflict matrix (rename/rename, rename/move, delete/edit, tag/tag),
  idempotent replay, clock skew, and a property test that replaying any order of
  the same op set converges to the same state.

## B. Folder Sync (local SAF tree ↔ channel folder) — opt-in per mapping

Three states are compared before any write:

1. **local now** — the current SAF tree (names, sizes, mtimes, content hashes for
   changed files);
2. **remote now** — the channel folder per our index (NOT a history scan);
3. **base** — the last successfully synced state (`sync_state` rows).

| local | remote | base | Action |
|---|---|---|---|
| changed | unchanged | old | upload local change |
| unchanged | changed | old | download remote change |
| changed | changed | old | **conflict** → ask: Keep Local / Keep Remote / Keep Both |
| new | absent | absent | upload |
| absent | new | absent | download |
| absent (deleted) | unchanged | old | delete remote — only with confirmation |
| unchanged | absent (deleted) | old | delete local — only with confirmation |

### Mandatory safety rules

1. **Mass-delete guard:** if a run would delete > 50 % of items, abort and ask.
2. **Dry-run preview** is always available and is what the UI shows first.
3. Reject nested mappings, duplicate remote paths, reserved temp names
   (`.tgc-tmp-*`), and names illegal on the target filesystem.
4. Abort if the remote scan is incomplete (partial index) — never infer deletes
   from an incomplete view.
5. Downloads: temp file → exact size check → SHA-256 → atomic rename.
6. Pause the queue while the vault is locked for encrypted mappings.
7. Keep a per-run report (added/updated/deleted/conflicts/skipped) in history.

### Tests (CI, no device needed)

- conflict matrix above, each row;
- mass-delete guard triggers exactly at >50 %;
- interrupted run resumes without duplicating uploads (idempotent by content
  hash);
- incomplete scan → no deletions;
- rename + edit in the same run;
- property test: applying a sync run twice changes nothing the second time.
