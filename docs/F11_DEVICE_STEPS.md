# F11 — One install, then updates from inside the app

The point of this phase is to end the cycle the user complained about: *"saya cape
instal copot dan instal copot aplikasi."* Everything here exists to make the **next**
install happen from inside the app, with the session intact.

Read the whole page before starting. Step 1 is the last manual install.

---

## 1. The last manual install

This build's certificate is `7fae27b7…`. Builds before `gate-updater-stable-key`
used per-run certificates, so Android will refuse to install this over one of those
unless the package names already differ (the `.agent` suffix).

- If the phone currently has a build from **before** `gate-updater-stable-key`,
  this one needs an uninstall first. **That is the last one.**
- After it is installed, every later build from this repository installs over it
  in place, and the Telegram session survives.

Then sign in **once**. Write the row id down; every later check refers to it.

**Expected:** the app opens signed in after the install, the channel list appears,
and the picker shows the channel used in F10.

---

## 2. Prove a real file survives the drive

This is the new capability, and the first device test of it.

1. Put a file of a few megabytes on the phone — a photo or a short video, not a
   text file. Something with a non-trivial size, so it needs several parts.
2. In the app, tap **Upload a real file & verify**.
3. Choose that file.
4. Watch the lines. They will read *Sealing…*, then *Uploaded N of M part(s)…*,
   then *Verifying M part(s) against the sealed file…*.
5. The final line must contain **`Verified:`** and the same size twice.

**What is being proven:** the file was sealed, cut into parts, each part was posted
with its own message id, every part was fetched back by that id, the parts were
placed at their recorded offsets, and the whole-file SHA-256 matched the digest of
the sealed file computed before anything was sent.

**If it says `Not verified:`** — copy the whole line. It names the part and both
lengths when a part came back short, and it distinguishes a digest mismatch from a
missing message id. Those are three different bugs.

**If it stops partway,** the line *Uploaded N of M part(s) are recorded; the next
attempt resumes* must appear, and the **Stored:** line must survive closing and
reopening the app. That is the manifest doing its job. Tap the button again with the
same file and it must continue from N, not from zero.

---

## 3. The file must come back out

Without this, section 2 proves an upload, not a drive.

1. With a completed upload, the **Stored:** line shows the file and `(complete)`.
2. Tap **Download it back and check the bytes**.
3. **Expected:** a line starting `Verified and unsealed:` naming the file and the
   byte count of the *plaintext*.
4. Open the downloaded file from the app's files directory and confirm it opens and
   is the original — a video should play, a photo should show.

The strongest version of this check: compare the downloaded file with the original
by hand. If they differ, the digest comparison is lying and that matters more than
anything else on this page.

---

## 4. The restart check

The manifest is the only index from message id to byte range, so its survival across
a process death is a feature, not housekeeping.

1. Force-stop the app (Settings → Apps → force stop).
2. Reopen it.
3. The **Stored:** line must still be there, with the same `N of M`.

If it is gone, the manifest was not persisted and a multi-part upload interrupted by
a kill would strand its bytes. Report that; do not treat it as cosmetic.

---

## 5. The updater, finally observed

This has never been seen working on a phone. Two separate claims need two separate
confirmations, and the second is the one that matters:

1. **The download happens.** After a new green build exists on `main`, open the app
   and tap the update button. **Expected:** a build number and a size, then the
   system installer appears.
2. **The install keeps the session.** Complete the install. **Do not uninstall
   anything.** Then:

   - the app opens **already signed in**,
   - the channel target is still selected,
   - the **Stored:** line from section 2 is still there.

All three together mean the update was in place and the data survived. Any one
missing means the install replaced the app instead of updating it, which is exactly
the failure this phase exists to end.

---

## What this page will not claim

- That the round trip works on a phone. It is compiled and unit-tested; a phone has
  not run it.
- That the updater installs. It has never been observed doing so.
- That the manifest survives a real process kill. It is written on every batch and
  read on every start, and that is a design, not a measurement.
- Anything about a second account — there is still only one.

Each of those becomes a fact only when the phone says so.
