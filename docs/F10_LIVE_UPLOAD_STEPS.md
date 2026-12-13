## F10 — live upload

**Status: proven on the device** (2026-12-14 01:20, report R15).

```
Upload verified: 205458 B sent, 205458 B back, sha256 cd22ea9a001a on both sides, message 18
```

That line is the whole claim: 205,458 bytes uploaded to `TGVault_TEST`, downloaded
back, and the two SHA-256 digests compared. The digest was computed twice — once in
Kotlin over the sealed file, once in Rust over the received bytes.

### What is still unconfirmed

Two wiring bugs from that same session are fixed but not yet seen working on the
phone (D-056):

1. **The picker survives a process death.** `showPicker` is now
   `rememberSaveable`, and the chosen channel is persisted in
   `UploadTargetStore`. To check: pick a channel, background the app, use other
   apps until Android kills it, come back — the channel should still be chosen.
2. **A cold start reaches the signed-in screen.** `SessionChoice` no longer
   refuses just because the `local-default` row exists. To check: close the app
   fully and reopen it; it should land on "Signed in" with the real account id.

### If something still fails

Each message says what it means; none of them is a raw Telegram identifier.

| What the screen says | What it means |
|---|---|
| `No channel chosen — pick one first` | the picker's choice did not persist; tap the picker again |
| `No open session — sign in first` | the session handle is gone; the cold start did not restore it |
| `Could not restore the stored session: ...` | launch found a row it could not open, and now says which step failed |
| `Stored session is no longer authorized by Telegram` | the session was revoked elsewhere; a fresh login is required |
| `Upload NOT verified: MISMATCH ... (local X, remote Y)` | the bytes came back different — silent corruption, report it |
| `Telegram is rate-limiting...` | wait a minute and retry once |

### Cleaning up debris

Diagnostics → *Remove stored session rows* deletes **all** rows, so a login is
required afterwards. It is the only way to remove the `local-default` debris, and
it is now optional: the app restores the real session even while that row is
present.
