package app.tgcloud.drive.bridge

import android.content.Context
import app.tgcloud.drive.bridge.ffi.ChannelChoice
import app.tgcloud.drive.bridge.ffi.ClassificationDto
import app.tgcloud.drive.bridge.ffi.CoreStatus
import app.tgcloud.drive.bridge.ffi.InputCheck
import app.tgcloud.drive.bridge.ffi.LoginStepResult
import app.tgcloud.drive.bridge.ffi.RangePlanDto
import app.tgcloud.drive.bridge.ffi.SessionHandle
import app.tgcloud.drive.bridge.ffi.SessionKeys
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import java.io.File

/**
 * Thin wrapper over the Rust core (UniFFI). No business logic lives in Kotlin
 * (docs/ARCHITECTURE.md §11.3): this class only loads the native library and
 * forwards calls, so the Compose layer never touches `System.loadLibrary` or
 * the generated `ffi` package directly.
 *
 * The generated bindings (`app.tgcloud.drive.bridge.ffi.tg_ffi.kt`) are
 * produced by `scripts/gen-kotlin-bindings.sh` from the same `uniffi` version
 * compiled into the .so; a version skew fails loudly with "UniFFI API checksum
 * mismatch" rather than misbehaving silently.
 *
 * **Every call below is fully qualified on purpose.** Kotlin resolves a member
 * function before a top-level import of the same name, so a bare `coreStatus()`
 * inside `CoreBridge.coreStatus()` would recurse into itself instead of calling
 * into Rust — a silent hang rather than a compile error.
 */
object CoreBridge {
    /** Bridge ABI version; must match tg-ffi BRIDGE_VERSION. */
    const val BRIDGE_VERSION: Int = 1

    /** True once the native library has been loaded successfully. */
    @Volatile
    var nativeLoaded: Boolean = false
        private set

    /** Last load failure, kept for the diagnostics screen. Never a secret. */
    @Volatile
    var loadError: String? = null
        private set

    /**
     * Absolute path of the app database, set once from the Activity.
     *
     * The core never guesses a location: Rust is given exactly the path Kotlin
     * chose, so backup/clear-data behaviour is the platform's, not ours.
     */
    @Volatile
    private var databasePath: String? = null

    /**
     * Set when the session count could not be read, so the UI can say "unknown"
     * instead of printing a `0` that looks like a measurement.
     *
     * D-040 was the same mistake in a different place: a marker that copies what
     * was written rather than measuring what is there. A failed read is not zero.
     */
    @Volatile
    var statusCountFailed: Boolean = false
        private set

    /** Test hook: simulate a failed count read on the JVM (no device, no core). */
    fun markStatusCountFailedForTest(failed: Boolean) {
        statusCountFailed = failed
    }

    /**
     * Cache directory for scratch files (encryption self-test, partial parts).
     *
     * Null until [initialize]; the UI treats null as "cannot run that test"
     * rather than inventing `/tmp`, which does not exist on Android.
     */
    @Volatile
    private var cacheDirPath: String? = null

    /** Point the core at the app's database (call from Application/Activity). */
    fun initialize(context: Context) {
        databasePath = File(context.filesDir, "tgcloud.db").absolutePath
        cacheDirPath = context.cacheDir.absolutePath
        loadNative()
    }

    /** Scratch directory, or null when [initialize] has not run. */
    fun cacheDirOrNull(): String? = cacheDirPath

    /**
     * The database path the core was given, or empty when [initialize] has not
     * run. Exposed (not secret) so screens can pass the *same* path to vault /
     * session calls instead of guessing one.
     */
    fun databasePathOrEmpty(): String = databasePath ?: ""

    /**
     * Load the native library exactly once.
     *
     * `@Synchronized`: the Application class loads it at startup and a screen
     * may still race it (a self-test pressed during launch). `System.loadLibrary`
     * is itself idempotent per class loader, but the `nativeLoaded` bookkeeping
     * around it is not, and a torn flag would make every later call fail
     * needlessly.
     */
    @Synchronized
    fun loadNative() {
        if (nativeLoaded) return
        try {
            System.loadLibrary("tg_ffi")
            nativeLoaded = true
            loadError = null
        } catch (t: Throwable) {
            nativeLoaded = false
            // Type *and* message: `UnsatisfiedLinkError` with a null message is
            // exactly what a missing `libjnidispatch.so` looks like, and the
            // class name is the only clue left (D-039).
            loadError = "${t.javaClass.simpleName}: ${t.message ?: "(no message)"}"
        }
    }

    /**
     * Round-trip check that the Kotlin bindings, the scaffolding and the .so
     * were all built from the same `uniffi` version.
     *
     * Returns the bridge version reported by Rust, or null when the native
     * library could not be loaded at all (e.g. unsupported ABI).
     */
    suspend fun ping(): UInt? {
        if (!ensureLoaded()) return null
        return try {
            app.tgcloud.drive.bridge.ffi.`ping`()
        } catch (t: Throwable) {
            recordFailure("ping", t)
            null
        }
    }

    /**
     * Core status for the home screen; null when the core is unavailable.
     *
     * When a database path has been supplied the real session count is read
     * from it. A database error is *not* flattened into "0 sessions": the last
     * status error is kept in [loadError] so the UI can say what went wrong.
     */
    suspend fun coreStatus(): CoreStatus? {
        if (!ensureLoaded()) return null
        val path = databasePath ?: return app.tgcloud.drive.bridge.ffi.`coreStatus`()
        return try {
            app.tgcloud.drive.bridge.ffi.`coreStatusAt`(path).also {
                statusCountFailed = false
            }
        } catch (t: Throwable) {
            statusCountFailed = true
            // `BridgeException` is a sealed *value* class in the generated
            // bindings, so it cannot be caught by its own name; the declared
            // throws already excluded everything else.
            //
            // `Throwable`, not `Exception`: a missing `libjnidispatch.so`
            // arrives as `UnsatisfiedLinkError`, which is an `Error`. Catching
            // only `Exception` let it escape to the main thread and force-close
            // the app on the diagnostics screen (D-039).
            recordFailure("coreStatus", t)
            // Fall back to the status without a count; the string stays honest
            // because the UI appends the stored message. The fallback is itself
            // guarded: if JNA is broken every call fails, not just the first.
            try {
                app.tgcloud.drive.bridge.ffi.`coreStatus`()
            } catch (t2: Throwable) {
                recordFailure("coreStatus (fallback)", t2)
                null
            }
        }
    }

    /** Byte-range → download-iterator settings, computed in Rust. */
    suspend fun rangePlan(offset: ULong, length: ULong, fileSize: ULong): RangePlanDto? {
        if (!ensureLoaded()) return null
        return try {
            app.tgcloud.drive.bridge.ffi.`rangePlan`(offset, length, fileSize)
        } catch (t: Throwable) {
            recordFailure("rangePlan", t)
            null
        }
    }

    /**
     * Validate a phone number with the same rules the login flow will apply.
     *
     * Returns null only when the core is unavailable; an *invalid number* is a
     * non-null [InputCheck] with `ok == false`, so the caller can distinguish
     * "cannot check" from "checked and rejected".
     */
    fun checkPhone(raw: String): InputCheck? {
        if (!ensureLoaded()) return null
        return try {
            app.tgcloud.drive.bridge.ffi.`checkPhone`(raw)
        } catch (t: Throwable) {
            // A JNA/UniFFI failure here must not take the process down; record
            // it where the diagnostics screen can show it.
            recordFailure("checkPhone", t)
            null
        }
    }

    /**
     * Key the sealed session is stored under.
     *
     * Stable per install and deliberately **not** the phone number: the row is
     * written before login completes, and a phone number would change on
     * re-login and leak user data into the database filename.
     */
    @Volatile
    var accountKey: String = "local-default"
        private set

    /**
     * The credentials + seal key the open session was created with.
     *
     * Kept only in memory, never written anywhere: `adoptAccountId` needs them to
     * re-seal the session under the real account id, because the seal binds the
     * account id as AAD and the old frame cannot simply be moved.
     */
    @Volatile
    private var pendingKeys: SessionKeys? = null

    /**
     * Open the long-lived Telegram session, restoring the sealed session when
     * one exists. Runs on [Dispatchers.IO] because the Rust side is
     * synchronous by design (see `core/tg-ffi/src/session.rs`).
     *
     * Returns null when the core is unavailable or no database path was set.
     * A failure is kept in [loadError] rather than thrown, so the UI can show
     * it; callers must treat null as "no session", never as "logged out".
     */
    suspend fun openSession(keys: SessionKeys): SessionHandle? =
        withContext(Dispatchers.IO) {
            if (!ensureLoaded()) return@withContext null
            val path = databasePath ?: return@withContext null
            try {
                app.tgcloud.drive.bridge.ffi.`openSessionAt`(path, keys, accountKey)
            } catch (t: Throwable) {
                recordFailure("bridge", t)
                null
            }
        }

    /**
     * The open session, kept between calls.
     *
     * Login is a sequence (request code → submit code → maybe password) and all
     * three steps must run on the **same** `SessionHandle`, because the login
     * token lives inside it. Re-opening per step would work only by accident
     * (all handles share one database row) and would throw away the pending
     * token; keeping one handle is both correct and cheaper.
     */
    @Volatile
    private var loginSession: SessionHandle? = null

    /**
     * The account id this process is currently using, or null before a session.
     *
     * [accountKey] moves from the placeholder to the real Telegram id once the
     * session is adopted (D-048), so this is the id a stored upload target should
     * be tagged with — not the startup placeholder.
     */
    fun currentAccountId(): String? =
        loginSession?.let { accountKey.takeIf { id -> id != "local-default" } }

    /**
     * The open session, for calls that need the handle itself.
     *
     * Exposed rather than wrapped so a caller can hand a whole `UploadRequest`
     * to Rust in one crossing; every such call still runs off the UI thread.
     */
    fun sessionHandle(): SessionHandle? = loginSession

    /** True when a session handle is open in this process. */
    fun hasOpenSession(): Boolean = loginSession != null

    /**
     * Open the session once, importing the Telegram account id into the
     * sealing account key.
     *
     * The row is keyed by the account id returned from `open_session_at` when
     * one exists, so a second account on the same phone does not overwrite the
     * first. Returns null when the core, the database path, or the credentials
     * are missing — the caller shows why.
     */
    suspend fun ensureSession(keys: SessionKeys): SessionHandle? = withContext(Dispatchers.IO) {
        loginSession?.let { return@withContext it }
        if (!ensureLoaded()) return@withContext null
        val path = databasePath ?: return@withContext null
        try {
            // `open_session_at` returns the account id when the sealed row
            // already belongs to an account; `accountKey` is the fallback for a
            // first, never-signed-in install.
            // After `adoptAccountId` the row lives under the real Telegram id, so
            // the placeholder id no longer points at it. Adopt it back at launch:
            // exactly one stored id that is not the placeholder means "this is
            // this app's session". Two or more ids means a real choice the UI
            // must present, so nothing is guessed.
            val stored = runCatching {
                app.tgcloud.drive.bridge.ffi.`storedAccountIds`(path)
            }.getOrNull().orEmpty()
            // The decision itself is a pure function (SessionChoice) so the
            // dangerous cases are unit-tested rather than hoped for.
            when (val choice = SessionChoice.decide(stored, accountKey)) {
                is SessionChoice.Fresh -> Unit
                is SessionChoice.Open -> accountKey = choice.accountId
                is SessionChoice.Refuse -> {
                    recordFailure("ensureSession", IllegalStateException(choice.reason))
                    return@withContext null
                }
            }
            val handle = app.tgcloud.drive.bridge.ffi.`openSessionAt`(path, keys, accountKey)
            loginSession = handle
            pendingKeys = keys
            handle
        } catch (t: Throwable) {
            recordFailure("ensureSession", t)
            null
        }
    }

    /**
     * Step 1: ask Telegram to send a login code.
     *
     * Returns the Rust-provided result, or null when the core is unavailable.
     * Every failure is a *result* (`step == "error"`), not an exception: a flood
     * wait is information the user needs, not a crash.
     */
    suspend fun requestLoginCode(phone: String, apiHash: String): LoginStepResult? =
        withContext(Dispatchers.IO) {
            val handle = loginSession ?: return@withContext null
            try {
                handle.`requestLoginCode`(phone, apiHash)
            } catch (t: Throwable) {
                recordFailure("requestLoginCode", t)
                null
            }
        }

    /** Step 2: submit the code Telegram sent. */
    suspend fun submitLoginCode(code: String): LoginStepResult? = withContext(Dispatchers.IO) {
        val handle = loginSession ?: return@withContext null
        try {
            handle.`submitLoginCode`(code)
        } catch (t: Throwable) {
            recordFailure("submitLoginCode", t)
            null
        }
    }

    /** Step 3: submit the two-factor password, when Telegram asks for it. */
    suspend fun submitPassword(password: String): LoginStepResult? = withContext(Dispatchers.IO) {
        val handle = loginSession ?: return@withContext null
        try {
            handle.`submitPassword`(password)
        } catch (t: Throwable) {
            recordFailure("submitPassword", t)
            null
        }
    }

    /** True when the session already holds an authorisation. */
    suspend fun isAuthorized(): Boolean = withContext(Dispatchers.IO) {
        val handle = loginSession ?: return@withContext false
        try {
            handle.`isAuthorized`()
        } catch (t: Throwable) {
            recordFailure("isAuthorized", t)
            false
        }
    }

    /**
     * Give the just-signed-in session its real Telegram account id.
     *
     * Before this, the row is stored under [accountKey] (`local-default`) because
     * the Telegram id is not known until sign-in completes. Left alone, the row
     * is both mislabelled in the UI and a collision risk for a second account.
     *
     * The core re-seals the live snapshot under the real id (the seal binds the
     * account id as AAD, so the bytes cannot simply be moved) and then drops the
     * placeholder. Returns the id now stored, or null when it could not be done —
     * the login itself already succeeded, so a failure here must not look like a
     * failed sign-in.
     */
    suspend fun adoptAccountId(realId: String): String? = withContext(Dispatchers.IO) {
        val handle = loginSession ?: return@withContext null
        val path = databasePath ?: return@withContext null
        val keys = pendingKeys ?: return@withContext null
        if (realId.isBlank() || realId == accountKey) return@withContext null
        try {
            val adopted = handle.adoptAccountId(path, keys, accountKey, realId)
            // From now on, launches must open the row under the real id.
            accountKey = adopted
            adopted
        } catch (t: Throwable) {
            recordFailure("adoptAccountId", t)
            null
        }
    }

    /** Flush pending session writes to disk (call when the app backgrounds). */
    suspend fun flushSession() {
        withContext(Dispatchers.IO) {
            val handle = loginSession ?: return@withContext
            try {
                handle.`flushSession`()
            } catch (t: Throwable) {
                recordFailure("flushSession", t)
            }
        }
    }

    /**
     * Stop the network and release the runtime.
     *
     * Idempotent on the Rust side. Dropping the handle here means a later
     * [ensureSession] builds a fresh one instead of using a dead runtime.
     */
    suspend fun closeSession() {
        withContext(Dispatchers.IO) {
            val handle = loginSession ?: return@withContext
            loginSession = null
            try {
                handle.`shutdown`()
            } catch (t: Throwable) {
                recordFailure("closeSession", t)
            }
        }
    }

    /**
     * Export a recovery bundle for one sealed file.
     *
     * Returns the bundle JSON, or null when the core is unavailable or the
     * file cannot be read with [keys]. The string is **not** a secret in the
     * clear — it holds re-wrapped slots — but it is the only way back into the
     * file, so the caller must encrypt it before writing it anywhere shared.
     */
    suspend fun exportRecovery(
        sealedPath: String,
        keys: List<app.tgcloud.drive.bridge.ffi.KeyInput>,
        bundlePassphrase: String,
        nowMs: ULong,
    ): String? = withContext(Dispatchers.IO) {
        if (!ensureLoaded()) return@withContext null
        try {
            app.tgcloud.drive.bridge.ffi.`exportRecoveryForFile`(
                sealedPath, keys, bundlePassphrase, nowMs,
            )
        } catch (t: Throwable) {
            recordFailure("bridge call", t)
            null
        }
    }

    /** Read-only facts about a bundle, so the UI can list what it covers. */
    suspend fun inspectRecovery(
        bundleJson: String,
    ): app.tgcloud.drive.bridge.ffi.BundleSummary? = withContext(Dispatchers.IO) {
        if (!ensureLoaded()) return@withContext null
        try {
            app.tgcloud.drive.bridge.ffi.`inspectRecoveryBundle`(bundleJson)
        } catch (t: Throwable) {
            recordFailure("bridge call", t)
            null
        }
    }

    /** Recover one file from a bundle; returns bytes written or null. */
    suspend fun recoverWithBundle(
        bundleJson: String,
        sealedPath: String,
        bundlePassphrase: String,
        outPath: String,
    ): app.tgcloud.drive.bridge.ffi.RangeResult? = withContext(Dispatchers.IO) {
        if (!ensureLoaded()) return@withContext null
        try {
            app.tgcloud.drive.bridge.ffi.`recoverFileWithBundle`(
                bundleJson, sealedPath, bundlePassphrase, outPath,
            )
        } catch (t: Throwable) {
            recordFailure("bridge call", t)
            null
        }
    }

    /**
     * Start a loopback stream for a sealed file and return the handle.
     *
     * The URL inside the handle is what a player opens. Closing the handle stops
     * the server; a caller that forgets leaks one port and one thread until the
     * process ends, so the UI closes in `onStop`.
     */
    suspend fun openStream(
        sealedPath: String,
        displayName: String,
        keys: List<app.tgcloud.drive.bridge.ffi.KeyInput>,
    ): app.tgcloud.drive.bridge.ffi.StreamHandle? = withContext(Dispatchers.IO) {
        if (!ensureLoaded()) return@withContext null
        try {
            app.tgcloud.drive.bridge.ffi.`openStream`(sealedPath, displayName, keys)
        } catch (t: Throwable) {
            recordFailure("bridge call", t)
            null
        }
    }

    /** Invalidate the account key (logout); the stored row stays until purged. */
    fun resetAccountKey() {
        accountKey = "local-default"
    }

    /**
     * Seal a byte buffer into `outPath` with the given keys.
     *
     * Synchronous work happens in Rust; this switches to [Dispatchers.IO] so a
     * 100 MB buffer does not stall the frame pump.
     */
    suspend fun encryptBytes(
        plaintext: ByteArray,
        outPath: String,
        keys: List<app.tgcloud.drive.bridge.ffi.KeyInput>,
        options: app.tgcloud.drive.bridge.ffi.SealOptions,
    ): app.tgcloud.drive.bridge.ffi.SealedInfo? = withContext(Dispatchers.IO) {
        if (!ensureLoaded()) return@withContext null
        try {
            app.tgcloud.drive.bridge.ffi.`encryptBytes`(plaintext, outPath, keys, options)
        } catch (t: Throwable) {
            recordFailure("bridge call", t)
            null
        }
    }

    /** Public header facts of a sealed file; needs no key. */
    suspend fun inspectSealed(
        sealedPath: String,
    ): app.tgcloud.drive.bridge.ffi.HeaderSummary? = withContext(Dispatchers.IO) {
        if (!ensureLoaded()) return@withContext null
        try {
            app.tgcloud.drive.bridge.ffi.`inspectSealed`(sealedPath)
        } catch (t: Throwable) {
            recordFailure("bridge call", t)
            null
        }
    }

    /** Decrypt `[offset, offset+len)` into `outPath`; returns bytes written. */
    suspend fun decryptRangeToFile(
        sealedPath: String,
        offset: ULong,
        length: ULong,
        keys: List<app.tgcloud.drive.bridge.ffi.KeyInput>,
        outPath: String,
    ): app.tgcloud.drive.bridge.ffi.RangeResult? = withContext(Dispatchers.IO) {
        if (!ensureLoaded()) return@withContext null
        try {
            app.tgcloud.drive.bridge.ffi.`decryptRangeToFile`(
                sealedPath, offset, length, keys, outPath,
            )
        } catch (t: Throwable) {
            recordFailure("bridge call", t)
            null
        }
    }

    /** Validate a login code locally, before any network round trip. */
    fun checkLoginCode(raw: String): InputCheck? {
        if (!ensureLoaded()) return null
        return try {
            app.tgcloud.drive.bridge.ffi.`checkLoginCode`(raw)
        } catch (t: Throwable) {
            recordFailure("checkLoginCode", t)
            null
        }
    }

    /** Map a Telegram error onto the retry-policy vocabulary used in Rust. */
    suspend fun classifyTelegramError(code: Int, name: String, value: UInt?): ClassificationDto? {
        if (!ensureLoaded()) return null
        return try {
            app.tgcloud.drive.bridge.ffi.`classifyTelegramError`(code, name, value)
        } catch (t: Throwable) {
            recordFailure("classifyTelegramError", t)
            null
        }
    }

    /**
     * Decrypt a whole sealed file to `outPath`, streaming.
     *
     * The Rust side closes records one window at a time, so this works on a
     * file far larger than the heap. `expectedSha256` may be empty to skip the
     * whole-file check; when given, a mismatch deletes the output rather than
     * leaving a plausible-looking wrong file.
     */
    suspend fun decryptFileToPath(
        sealedPath: String,
        outPath: String,
        keys: List<app.tgcloud.drive.bridge.ffi.KeyInput>,
        expectedSha256: String,
    ): ULong? = withContext(Dispatchers.IO) {
        if (!ensureLoaded()) return@withContext null
        try {
            app.tgcloud.drive.bridge.ffi.`decryptFileToPath`(
                sealedPath, outPath, keys, expectedSha256,
            )
        } catch (t: Throwable) {
            recordFailure("decryptFileToPath", t)
            null
        }
    }

    /** Size/structure of a sealed file; needs no key. */
    suspend fun sealedFacts(
        sealedPath: String,
    ): app.tgcloud.drive.bridge.ffi.SealedFileFacts? = withContext(Dispatchers.IO) {
        if (!ensureLoaded()) return@withContext null
        try {
            app.tgcloud.drive.bridge.ffi.`sealedFacts`(sealedPath)
        } catch (t: Throwable) {
            recordFailure("sealedFacts", t)
            null
        }
    }

    /**
     * Account ids that currently have a stored session. Ids only — never a
     * phone number, never session bytes.
     *
     * Exists because of D-040: a diagnostics probe used to write a row for an
     * account that never logged in, and that row is still on devices that ran
     * the old build. It has to be removable without a factory reset.
     */
    suspend fun storedAccountIds(): List<String> = withContext(Dispatchers.IO) {
        if (!ensureLoaded()) return@withContext emptyList()
        val path = databasePath ?: return@withContext emptyList()
        try {
            app.tgcloud.drive.bridge.ffi.`storedAccountIds`(path)
        } catch (t: Throwable) {
            recordFailure("storedAccountIds", t)
            emptyList()
        }
    }

    /**
     * Where uploads go, chosen by the user from [listChannels].
     *
     * Held in memory only: an `access_hash` is bound to the session that obtained
     * it, so persisting one and reusing it after a re-login would fail in a way
     * that looks like a permission bug. Re-pick after signing in again.
     */
    @Volatile
    var uploadTarget: app.tgcloud.drive.bridge.ffi.UploadTarget? = null
        private set

    /** Set (or clear) the upload target from the picker. */
    fun setUploadTarget(target: app.tgcloud.drive.bridge.ffi.UploadTarget?) {
        uploadTarget = target
    }

    /**
     * Ask Telegram which channels this account can post to.
     *
     * The first call here that reaches the network for something other than
     * sign-in. Returns a result rather than throwing: "Telegram refused / the
     * network died" is information the picker must show, and an empty list would
     * be indistinguishable from "you have no channels".
     */
    suspend fun listChannels(): Result<List<ChannelChoice>> = withContext(Dispatchers.IO) {
        val handle = loginSession
            ?: return@withContext Result.failure(IllegalStateException("no open session"))
        try {
            Result.success(handle.listChannels())
        } catch (t: Throwable) {
            recordFailure("listChannels", t)
            Result.failure(t)
        }
    }

    /** Remove one stored session; returns true when a row was deleted. */
    suspend fun forgetSession(accountId: String): Boolean = withContext(Dispatchers.IO) {
        if (!ensureLoaded()) return@withContext false
        val path = databasePath ?: return@withContext false
        try {
            app.tgcloud.drive.bridge.ffi.`forgetSession`(path, accountId)
        } catch (t: Throwable) {
            recordFailure("forgetSession", t)
            false
        }
    }

    private fun ensureLoaded(): Boolean {
        loadNative()
        return nativeLoaded
    }

    /**
     * Record a bridge failure without throwing.
     *
     * The class name matters: a `java.lang.UnsatisfiedLinkError` from JNA means
     * a native dependency is missing from the APK, not that the user did
     * something wrong, and that distinction is the whole diagnosis.
     */
    private fun recordFailure(what: String, t: Throwable) {
        loadError = "$what: ${t.javaClass.name}: ${t.message ?: "(no message)"}"
        // A link error means the process *has* `libtg_ffi.so` but cannot reach
        // it — JNA's own dispatch library was missing from the APK. Leaving
        // `nativeLoaded` true would make the status line claim "loaded" while
        // every call fails, which is precisely the kind of lying status this
        // app is supposed to avoid (D-039).
        if (t is UnsatisfiedLinkError || t is ExceptionInInitializerError) {
            nativeLoaded = false
        }
    }

    /**
     * Diagnostics snapshot for the home screen: proves whether the native
     * library is actually present before blaming anything else.
     */
    fun nativeStatusLine(): String =
        if (nativeLoaded) "native: loaded"
        else "native: NOT loaded" + (loadError?.let { " ($it)" } ?: "")
}
