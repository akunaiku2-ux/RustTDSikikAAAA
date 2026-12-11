# REA — `daveragos/telegrive`

**Pinned commit:** `ff6e448425e2beddd60833458963ae0be01b7d6c` (2026-11-28, main)
**License:** GPL-3.0 (root `LICENSE`, 35,149 bytes). **Clean-room only — no code
copying.** Everything below is behaviour read and paraphrased.
**Stack:** Flutter/Dart (`pubspec.yaml`: SDK ^3.13.3), `handy_tdlib ^2.3.10`,
drift (SQLite), riverpod, go_router, media_kit, pdfrx.

## 1. Android build `[TERVERIFIKASI-KODE]`

`android/app/build.gradle.kts` requires a **locally built TDLib**
(`libtdjson.so`) produced by `tool/build_tdlib_android.sh`:
- 16 KB page size,
- OpenSSL linked,
- `libcrypto.so`/`libssl.so` excluded from packaging.

This is the strongest confirmation in any reference repo that **16 KB page
alignment is real and must be enforced** — our CI runs
`zipalign -c -P 16` + ELF checks (proven green, run `48893521958`).

## 2. The "channel is the drive" model `[TERVERIFIKASI-KODE]` (`TECHNICAL.md`)

A private channel holds everything, and **each message carries all data needed
to rebuild the drive**:

| Message kind | Content |
|---|---|
| `tgdrive2` | pinned text "drive message" marking the channel as a drive |
| `tgfolder2` | one folder |
| `tgalbum2` | one album |
| `tgfile2` | one file (document) |
| `tgpart2` | a later part of a split file |
| `tgindex2` | a gzipped copy of the index (document) |

The details line is a spoiler-folded quote: `<kind>;<key>=<value>;…` with `%XX`
escaping for `%`, `;`, `#`, `@`, `$`, controls and bidi marks. Human-readable
lines (bold name ≤96 chars, hashtags, "Part n of 3") sit above it and are never
parsed back except the details line.

**Directly relevant to us:**
1. **Index copy in the channel** (`tgindex2`) is the same idea as our
   snapshot-in-channel (§14.3) — validated by an independent implementation.
2. **Hashtag-per-folder + `#starred`/`#trash`** is a genuinely good UX trick for
   reading the drive from any Telegram client.
3. Escaping rules for a delimiter-separated caption are a hazard (`%XX` for
   bidi marks). We use JSON, which removes the whole class of bug.
4. Split-file naming `movie.mkv.001` with `parts`/`part` fields — we instead
   keep parts as opaque documents referenced by the manifest (cleaner deletes).

## 3. Drive discovery algorithm (worth understanding)

1. Try the last-used channel, verifying the account created it.
2. Search chats for channels titled *Telegrive*; if none, load the chat list and
   check **every archived channel** (catches a renamed drive).
3. Accept a candidate only if the account created it and the drive message is
   present (pinned last, another pin, or search by kind `tgdrive2`).
4. Otherwise create a new drive.
5. Re-validate the remembered drive-message id on each open; re-pin if
   unpinned; only send a new one when Telegram says it no longer exists.

**Our adaptation:** a `drive_id` document pinned in the channel + a local
`channels.kind` cache; never search the whole dialog list on each launch (that
is a rate-limit hazard), only on explicit "attach existing channel".

## 4. Caching / offline

Drift index for speed and offline use; the channel is the source of truth; the
app writes to Telegram first and indexes what comes back. Same philosophy as our
§11.3 (Rust as single source of truth) but inverted origin (network-first).

## 5. Weaknesses to close

- Format is caption-bound → 1024-character ceiling and hard-to-version parsing.
- No multi-device conflict model beyond "Telegram is the truth".
- TDLib must be built locally (build friction; our CI builds everything).
- GPL-3.0 → cannot reuse code even if desirable.

## 6. Scores

| Feature | Stability | Lightness | Complexity | License risk |
|---|---|---|---|---|
| 16 KB ELF handling | 5 | 5 | 1 | 5 (GPL → clean-room) |
| Channel-as-drive model | 4 | 4 | 3 | 5 |
| Caption details line | 3 | 5 | 3 | 5 |
| Drive discovery | 3 | 4 | 3 | 5 |
