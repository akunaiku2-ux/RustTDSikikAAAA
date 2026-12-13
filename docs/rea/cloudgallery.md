# REA — `AKS-Labs/CloudGallery`

**Pinned commit:** `9a55b2f5f253420cbd09f581263020f88bd1e24c` (2026-06-13, "v0.7", main)
**License:** GPL-3.0 (root `LICENSE`, 35,149 bytes) → **clean-room only**.
**Stack:** native Android (Kotlin), `app/build.gradle.kts`: compileSdk 36,
minSdk 29, targetSdk 36, Java 8 source level, Compose compiler 1.5.14, kapt
Room, Retrofit, Coil, WorkManager, Paging.

## 1. Approach: Bot API, not MTProto `[TERVERIFIKASI-KODE]`

`app/src/main/java/com/akslabs/cloudgallery/api/BotApi.kt` uses the
`kotlintelegrambot` wrapper (`sendDocument`), and for **forum topics** it posts
directly with OkHttp multipart to
`https://api.telegram.org/bot<token>/sendDocument`. A
`ConcurrentHashMap topicCache` caches topic ids. OkHttp timeouts are
60 s connect / 60 s write / 120 s read. The bot token is stored encrypted in
Preferences. A `/start` handler captures and stores the `chatId`.

`TelegramRawApi.kt` is a **Retrofit** client whose base URL embeds the token,
used only for validation calls (`getChat`), with minimal response models so
unknown fields (e.g. `pinned_message`) do not break parsing.

## 2. Why we do NOT use this approach

| Issue | Consequence |
|---|---|
| Public Bot API caps uploads at 50 MB (documented Telegram limit) | cannot store multi-GB files |
| Token in URL → leaks in logs/proxies if not careful | secret-handling risk |
| No resumable upload, no part splitting | large files impossible |
| No range streaming | video/Gallery playback is limited |
| Bot-only means no user-account channels | weaker privacy model |

The prompt forbids a local Bot API server (§26) and requires >2 GB files, so
**MTProto with a user account + optional bots for parallelism** is the only
path. CloudGallery is useful here precisely as a **negative** reference: it
shows the ceiling of the Bot API approach.

## 3. What is genuinely good and worth adapting (ideas only)

- **Encrypted token at rest** (they use Preferences; we use Keystore-wrapped
  storage) — same principle, better backing.
- **Minimal response models** for lenient JSON parsing: robust against API
  drift. Our Rust code should deserialize with `#[serde(default)]` on optional
  fields for the same reason.
- **Explicit timeouts** on every HTTP client — we adopt for `tg-fetch`
  (connect/read/write) and for the loopback stream server.
- **Forum topics as folders** — a nice mapping, but our folder model lives in
  our own index, not in Telegram topics.

## 4. Quality observations

- minSdk 29 excludes Android 8.0/8.1 unnecessarily for a gallery app; ours is 26.
- Java 8 source level with modern Compose is a mismatch; ours targets 17.
- kapt (not KSP) slows builds; ours avoids annotation processing entirely.
- GPL-3.0 → no code reuse.

## 5. Scores

| Feature | Stability | Lightness | Complexity | License risk |
|---|---|---|---|---|
| Bot API document upload | 4 | 5 | 1 | 5 (GPL) |
| Topic-as-folder mapping | 3 | 4 | 2 | 5 |
| Encrypted token storage | 3 | 5 | 1 | 5 |
| Retrofit minimal models | 5 | 5 | 1 | 5 |
