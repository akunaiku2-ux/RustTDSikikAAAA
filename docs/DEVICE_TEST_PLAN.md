# Device Test Plan (user-run)

CI cannot measure RAM, battery, cold start, thermal behaviour or real
foreground-service limits. These steps produce the numbers that go into
`docs/TEST_REPORT.md`. **Never paste credentials or Telegram data** into issues;
redact logs.

## 0. Prepare

```bash
adb devices
adb install -r telegram-cloud-drive-arm64-v8a-vX.Y.Z.apk
adb shell dumpsys package app.tgcloud.drive | grep -E "versionName|firstInstallTime"
```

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
