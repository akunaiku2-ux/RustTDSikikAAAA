## F10 — the first live upload, step by step

**Build to install:** run `49121249150`, artifact `tg-cloud-debug-arm64`
(package `app.tgcloud.drive.agent`, 25,811,023 bytes).

### Before the upload

1. **Install the new APK.** This runner has a new debug certificate, so if the
   phone refuses to update, uninstall first — that means signing in again, which
   is expected, not a bug.
2. **Open Diagnostics → "Remove stored session rows".** It will name
   `6137268747` and `local-default`. `local-default` is the debris D-053 wrote and
   is safe to delete. The button deletes **all** rows, so expect one fresh sign-in.
3. **Sign in.** Expect the real account id in Diagnostics — not `local-default`.
4. **Tap "Choose upload channel"** and pick **TGVault_TEST**. The picker should list
   10 channels.

### The upload

5. Go back to Diagnostics and tap **"Test upload + download (live)"**.

**A pass looks like this:**

```
Upload verified: 204800 B sent, 204800 B back, sha256 <12 hex> on both sides, message <id>
```

Both digests identical, both byte counts equal, a real message id.

**A failure looks like one of these, and each is informative:**

| What the screen says | What it means |
|---|---|
| `No channel chosen — pick one first` | step 4 did not take |
| `No open session — sign in first` | the session handle is gone; re-open it |
| `... message 0 is not in this channel` | the manifest-clone bug is back — tell me, do not retry |
| `Upload NOT verified: MISMATCH ... (local X, remote Y)` | the bytes differ: the upload is silently corrupting data |
| `Telegram is rate-limiting...` | wait a minute and retry once |

### What I still cannot claim

No file has been uploaded by this app yet. Until that line appears with matching
digests, "upload works" stays unsaid — the same rule that has applied to every
decrypt path since F6.
