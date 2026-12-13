# Device Test Plan (user-run)

CI cannot measure RAM, battery, cold start, thermal behaviour or real
foreground-service limits. These steps produce the numbers that go into
`docs/TEST_REPORT.md`. **Never paste credentials or Telegram data** into issues;
redact logs.

## 0. Prepare

### 0a. Get the APK onto the phone (no PC needed)

The APK lives in the CI artifact, which requires a GitHub login to download —
so open GitHub **in the phone's browser**, sign in, then:
`Actions` → `ci` → newest green run → **Artifacts** → `tg-cloud-debug-arm64`.
The browser downloads a `.zip`; open it with the Files app and extract
`app-debug.apk`.

Alternative without touching the phone's browser: download on a computer, then

```bash
adb push app-debug.apk /sdcard/Download/
```

or send it to yourself (Drive/email/USB) — an APK is not a secret, but never
send a *signed release with your own key's provenance claims* through a channel
that alters files silently; verify the checksum after transfer instead:

```bash
# on the phone (Termux) or on the PC before pushing
sha256sum app-debug.apk
```

### 0b. Allow the install

Android 8+ blocks sideloading until you allow it per app: when you tap the APK,
Android opens *Settings → Install unknown apps* and asks which app may install
it — pick your file manager or browser. This is per-source and reversible.

If Play Protect warns "unsafe app blocked", that is because the APK is not from
Play. Tap **More details → Install anyway** *only* if you built it yourself or
trust this repository; the warning is accurate about the provenance.

### 0c. Install and confirm

```bash
adb devices                      # must list your phone (USB debugging on)
adb install -r app-debug.apk      # -r: reinstall keeping data
adb shell dumpsys package app.tgcloud.drive | grep -E "versionName|firstInstallTime"
```

Or tap the APK in the Files app and choose **Install**.

**Important:** the CI debug APK is signed with a throwaway key. A later *release*
build cannot be installed over it — uninstall the debug build first
(`adb uninstall app.tgcloud.drive`), which also deletes its data.

### 0d. What you should see first

The app opens on the login screen. Press the back button / use the home options
until you reach the home screen with four self-test buttons:

| Button | Expected result |
|---|---|
| Test encrypted session storage | `sealed session round-trip: OK (Keystore key)` |
| Test file encryption (TGCE) | `TGCE: N record(s) … range matches plaintext` |
| Test recovery bundle | `Recovery: 1 object(s) in bundle … matches original` |
| Test range streaming (HTTP) | `HTTP video/mp4 · port … two ranges match (seek works)` |

If a button reports "Keystore key unavailable", the device's keystore could not
provide a key — that is a **real finding**, record it (row 19).

## 1. Cold start (< 2 s target on a mid-range phone)

```bash
adb shell am force-stop app.tgcloud.drive
adb shell am start -W -n app.tgcloud.drive/.MainActivity
# record "TotalTime" from the output
```

## 2. Idle memory (< 150 MB target)

```bash
adb shell am start -n app.tgcloud.drive/.MainActivity
sleep 30
adb shell dumpsys meminfo app.tgcloud.drive | grep -E "TOTAL PSS|TOTAL RSS"
```

## 3. Upload memory (< 300 MB target) and CPU

```bash
# start a big upload in the UI, then:
adb shell dumpsys meminfo app.tgcloud.drive | grep "TOTAL PSS"
adb shell top -b -n 1 | grep tgcloud
```

## 4. Battery (30-minute upload)

```bash
adb shell dumpsys batterystats --reset
# run the upload for 30 minutes
adb shell dumpsys batterystats app.tgcloud.drive | head -80
```

## 4b. If the app force-closes

The app now catches its own crashes. Open **Diagnostics & self-tests** (button on
the sign-in screen) — a captured crash shows at the top with a **Copy crash
report** button. Send that text; it contains the stack trace, device model, API
level and whether the native library loaded, and **no** phone number, code or
password.

Without that screen, or for a crash during startup:

```bash
adb logcat -b crash -d | tail -60
adb logcat -d | grep -E "tg_ffi|tgcloud|trollsoft|UnsatisfiedLink|JNA|FATAL" | tail -40
```

## 5. Functional journeys (record pass/fail + observations)

| # | Journey | Expected |
|---|---|---|
| 1 | Login with own api_id/api_hash, code, 2FA | session survives app restart |
| 2 | Upload 10 MB file | appears in list, SHA-256 matches |
| 3 | Upload > 2 GB file | split into parts, manifest valid, resumable after force-stop |
| 4 | Download and verify | file published only when complete |
| 5 | Stream + seek (internal player) | seek works, no corruption |
| 6 | Open in external player | VLC/MX plays via loopback URL |
| 7 | Kill app mid-transfer, reopen | queue resumes, no duplicate parts |
| 8 | Airplane mode mid-transfer | status "Menunggu Jaringan", resumes on reconnect |
| 9 | Flood wait (deliberately many ops) | cooling countdown shown, bot rotated |
| 10 | Reboot | queue restored (if BOOT_COMPLETED enabled) |
| 11 | Rotation / multi-window | state preserved |
| 12 | Battery saver on | transfers continue or pause gracefully |
| 13 | 24-hour soak | no crash, no runaway memory |
| 14 | Torrent/magnet → Telegram | files land in channel, temp cleaned |
| 15 | Link → Telegram | Content-Disposition name used |
| 16 | Encryption: encrypt, close vault, reopen | locked items unreadable, fail-closed messages |
| 17 | Recovery drill | bundle import restores access |
| 18 | Folder Sync dry-run + apply | conflicts surfaced, no silent deletes |
| 19 | **F6 now:** tap "Test encrypted session storage" | "OK (Keystore key)" — proves the TEE-derived key seals/opens the session row on this device |
| 20 | **F6 now:** tap "Test file encryption (TGCE)" | `records`, sealed size and "range matches plaintext"; the fetched window must be far smaller than the file |
| 21 | **F6 now:** Settings → clear app data, reopen | key still present (it is Keystore-bound, not app-data-bound) and the earlier probe now reports an empty vault; uninstall+reinstall → new key, old rows unreadable |
| 22 | **F6 now:** copy `tgcloud.db` to a second phone | rows do **not** open (device-bound key); the app must say "not unsealed", not crash |

## 6. Report

Open a **Device test report** issue with the table filled in and the measured
numbers. `[BELUM DIVERIFIKASI DI PERANGKAT]` is the default state of every row
until such a report exists.
