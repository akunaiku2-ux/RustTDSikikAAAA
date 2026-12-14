# F11 — what the phone has to prove

Everything below compiles, is unit-tested, and has been green in CI. None of it has
been observed on hardware. This file is the list, in the order that fails cheapest.

Builds install over each other with the session intact: the signing key is stable
(`7FAE27B7…`, verified from the APK every run) and `versionCode` is now the CI run
number, so 327 can install over 326.

---

## 1. The update installs itself (D-061)

This is the first test because it makes every later test cheaper: no cable.

1. On the installed build, press **Update**. The app downloads the newest APK with an
   artifact still alive, checks the package and the versionCode, and hands it to the
   system.
2. Android shows its own confirmation. Accept it.
3. The app restarts. **The session must still be signed in** — this is the whole point.
4. The screen shows a sentence from the install result, not just "Installing…".
5. Settings → Apps → TG Cloud: the version code is the run number of the build, and it
   is higher than before.

What a failure looks like, and what it means:

| Sentence on screen | Cause |
|---|---|
| "already up to date" | the artifact's versionCode did not rise — check the `versionCode:` line in that run's `apk verify` job |
| "Android blocked the install" | the install permission was not granted; Settings → Install unknown apps |
| "a build with the same or a higher version is installed" | the `.agent` package is installed and the download is a different package, or the reverse |
| "signature" / nothing at all | the signing key changed, which the apk-verify job would have caught before the APK existed |

## 2. A file larger than the heap (the streaming seal)

The code before this was device-proven at 205,458 B. The streaming path has never
carried a real file.

1. Pick a file of **at least 300 MB** from a provider that reports a size (Downloads,
   Drive, a USB stick via the file manager all do).
2. The screen must say "Sealing … (streamed)…", not fail with an out-of-memory kill.
3. Wait for the round trip. The result must say **verified** with the same sha256 on
   both sides, and the byte counts must match the original file exactly.
4. Then fetch it back from the library and compare sha256 on the phone (`sha256sum` via
   Termux, or the file manager's checksum view).

A 300 MB file is 600 parts at 512 KiB; expect it to take minutes on a phone data
connection, and expect Telegram to rate-limit. The upload resumes from the saved
manifest, so a `FLOOD` wait is not a restart.

## 3. The drive operations, none of which have run on hardware

Each was written to fail safely, and none of them has failed on a phone.

| Operation | What to observe |
|---|---|
| **Two channels** | Upload to A, switch to B, fetch the file from A's row. It must come from A (the row carries its own channel and `access_hash`). |
| **Delete** | Delete a file. The row must disappear *and* the parts must go from the channel. A half success must name which half. |
| **Rename** | Rename a file, force-stop, reopen. The new name must still be there, and the file must still fetch — the name is not used when reading parts back. |
| **List survives** | Upload three files, force-stop, reopen. All three rows must be there. |
| **Restore a session** | Kill the app, reopen, upload without signing in again. |

## 4. Still unproven from earlier phases

- `get_messages_by_id` live (used by the fetch path)
- a second account alongside the first
- Argon2id known-answer test — timing only, no correctness claim

---

## Recording it

A device session counts as evidence only if it produces numbers, not adjectives:
byte counts on both sides, sha256 on both sides, the versionCode before and after, and
the exact sentence the screen showed. Anything less stays in the "green in CI, not
proven on hardware" column of `docs/STATUS.md` — which is where all of the above still
is.
