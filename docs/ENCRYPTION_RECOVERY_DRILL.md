# Encryption Recovery Drill

**Status: procedure defined now; the logic test runs in CI once encryption
lands (F6). The app-side steps remain `[BELUM DIVERIFIKASI]` until a user runs
them.**

## Purpose

Prove that data encrypted with your vault can be recovered after losing the app
installation, using only:
1. your passphrase / recovery bundle, and
2. the ciphertext objects in your Telegram channel.

## Part 1 — logic drill (CI, automated)

`cargo test -p tg-chunk` (F6) must pass:

1. Create a virtual object (1 MiB random) and encrypt with slot = vault key.
2. Drop the vault key; open with the recovery bundle → succeeds, plaintext
   matches SHA-256.
3. Open with a wrong passphrase → fails closed (typed error, no partial output).
4. Corrupt one ciphertext byte → fails closed on that chunk, does not publish.
5. Random range decrypt test: 100 random `[a,b)` ranges match the plaintext.
6. Nonce uniqueness over 10⁶ chunk indexes.

Evidence format requirement: run URL + id + SHA + job conclusion.

## Part 2 — app drill (user, on device)

1. Create a vault, add 3 files (one large enough to split, e.g. 3 GB).
2. Enable auto-lock (e.g. 1 minute).
3. **Export the recovery bundle** to a location outside the phone (e.g. print it
   or save to a password manager).
4. Force-stop the app; wait for auto-lock; reopen → locked items must refuse to
   preview/stream with a clear message (fail closed).
5. Clear app data (**destructive — do this only with test data**).
6. Reinstall, log in to the same Telegram account, attach the same channel.
7. Import the recovery bundle + passphrase.
8. Re-download and verify all 3 files by SHA-256.

## Expected result

All files byte-identical. Any deviation is a **release blocker** and must be
recorded in `docs/LIMITATIONS.md`.

## What this drill does NOT prove

- That the cryptography is free of flaws (no audit).
- That a lost passphrase can be recovered (it cannot — by design).
