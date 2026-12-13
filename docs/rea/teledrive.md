# REA — `Mahmud0808/TeleDrive`

**Pinned commit:** `ce2692edaa9d21b44f0699c2e3e49ef3ea4e4198` (2026-12-09, `master`)
**License:** Apache-2.0 (root `LICENSE`, 11,350 bytes, present at pinned commit).
**The only reference repo whose code may be studied for reuse with attribution.**
We still re-implement; nothing is copied verbatim.
**Stack:** Kotlin/Compose Android + KMP `shared` module; **TDLib 1.8.56** via
`it.tdlight` (tdlight 3.5.5+td.1.8.66); Koin, Room, WorkManager, Media3, Coil.

## 1. Build configuration `[TERVERIFIKASI-KODE]`

`gradle/libs.versions.toml` @ pinned SHA:

| Item | Version |
|---|---|
| app version | 1.7.1 (code 13) |
| AGP / Kotlin | 9.4.1 / 2.4.20 |
| compileSdk / minSdk / targetSdk | 37 / 26 / 37 |
| Compose BOM / material3 | 2026.09.00 / 1.5.0-alpha22 |
| Gradle wrapper | 9.7.0 |
| coroutines / serialization | 1.11.0 / 1.11.0 |
| Koin / Room / WorkManager | 4.2.2 / 2.8.5 / 2.11.2 |
| Media3 / Coil | 1.11.1 / 3.6.3 |
| Java | 17 |

`android/build.gradle.kts` uses **ABI splits** (`arm64-v8a`, `armeabi-v7a`,
`x86`, `x86_64`, universal) and CI keystore injection via env vars.

**Our divergence:** we ship **one arm64-v8a APK only** (prompt §10), and we do
not use TDLib's packaged native libs if the grammers path wins (F2 spike).

## 2. Telegram layer `[TERVERIFIKASI-KODE]`

| File | Behaviour |
|---|---|
| `shared/.../core/telegram/TelegramLimits.kt` | 512 KiB parts; 4000 parts regular (≈1.95 GiB), 8000 premium (≈3.9 GiB); caption 1024 / 2048 premium |
| `shared/.../core/telegram/TelegramPacer.kt` | token bucket **20 requests/min, burst 5**; global flood-wait hold; fallback 5 s |
| `shared/.../core/telegram/ForegroundReconnector.kt` | reconnect while foregrounded |
| `shared/.../core/telegram/NetworkSettler.kt` | network-change settling |
| `shared/.../data/remote/telegram/RemoteFileManifest.kt` | **caption-encoded metadata** with 1–2 char keys (`v,id,n,p,fid,m,s,h,hd,ar,fv,tr,e,ct,mt,w,ht,d,pc,pi,po,ps,icon`), `VERSION = 1`, `PART_VERSION = 2`, `isPart = partCount > 1` |

**Ideas adopted (as design, re-implemented):**
- a **global flood-wait hold** in addition to per-bot cooldown — even the user
  account can be flooded, so our `tg-botpool` must support an account-level
  hold (added to `docs/ARCHITECTURE.md §13.5` as an action item for F3);
- compact metadata in captions is attractive but we prefer a JSON manifest
  **document** (our §14.2) because captions cap at 1024 chars and are hard to
  version safely;
- part counts from premium vs regular accounts drive **our** `part_size` cap
  choice (`1_900_000_000` < 4000 × 512 KiB).

`RemoteFileManifest` key shortening is a good engineering trick, but it makes
forward-compatibility fragile (`VERSION`/`PART_VERSION` split). Our manifest is
versioned JSON with explicit fields and a strict validator (`tg-chunk`).

## 3. UI/UX patterns

Single-activity Compose with Koin-injected ViewModels; Material 3 expressive
surface; bottom navigation with a media/photos tab, file browser, transfers.
**Weakness:** heavy dependency surface (Room + Koin + Paging + Paging3 +
Telephoto + Zip4j + Zxing + VLCJ) inflates APK size; our app keeps the Compose
UI thin and pushes logic to Rust.

## 4. Data model

Room with file/folder/part entities. No channel-resident index (TDLib database
is the local truth) → **cross-device consistency is weak**, which our
snapshot+oplog closes.

## 5. Known weaknesses (from code + docs)

- TDLib native libraries are large (multi-MB per ABI) — with arm64-only we
  avoid the multiplication, but the binary is still heavy.
- ABI splits produce 4 APKs + universal → more install paths to test.
- Caption manifests can silently truncate at 1024 chars.
- Room + Koin + Paging adds startup cost (needs a device measurement).

## 6. Scores (1–5)

| Feature | Stability | Lightness | Complexity | License risk |
|---|---|---|---|---|
| TDLib integration | 5 | 2 | 4 | 1 (Apache-2.0, safe to study) |
| Token-bucket pacer | 4 | 5 | 2 | 1 |
| Caption manifests | 3 | 5 | 2 | 1 |
| Compose M3 UI | 5 | 2 | 3 | 1 |
| ABI splits | 5 | 1 | 1 | 1 |
