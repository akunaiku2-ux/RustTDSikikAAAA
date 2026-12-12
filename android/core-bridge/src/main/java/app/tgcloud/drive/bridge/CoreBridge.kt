package app.tgcloud.drive.bridge

import android.content.Context
import app.tgcloud.drive.bridge.ffi.ClassificationDto
import app.tgcloud.drive.bridge.ffi.CoreStatus
import app.tgcloud.drive.bridge.ffi.InputCheck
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
            // Message only: load failures never carry credentials, and the UI
            // needs something to show on devices with an unsupported ABI.
            loadError = t.message ?: t::class.java.simpleName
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
        return app.tgcloud.drive.bridge.ffi.`ping`()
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
            app.tgcloud.drive.bridge.ffi.`coreStatusAt`(path)
        } catch (e: Exception) {
            // `BridgeException` is a sealed *value* class in the generated
            // bindings, so it cannot be caught by its own name; the declared
            // throws already excluded everything else.
            loadError = e.message
            // Fall back to the status without a count; the string stays honest
            // because the UI appends the stored message.
            app.tgcloud.drive.bridge.ffi.`coreStatus`()
        }
    }

    /** Byte-range → download-iterator settings, computed in Rust. */
    suspend fun rangePlan(offset: ULong, length: ULong, fileSize: ULong): RangePlanDto? {
        if (!ensureLoaded()) return null
        return app.tgcloud.drive.bridge.ffi.`rangePlan`(offset, length, fileSize)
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
            loadError = "checkPhone: ${t.javaClass.simpleName}: ${t.message}"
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
            } catch (e: Exception) {
                loadError = e.message
                null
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
        } catch (e: Exception) {
            loadError = e.message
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
        } catch (e: Exception) {
            loadError = e.message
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
        } catch (e: Exception) {
            loadError = e.message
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
        } catch (e: Exception) {
            loadError = e.message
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
        } catch (e: Exception) {
            loadError = e.message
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
        } catch (e: Exception) {
            loadError = e.message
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
        } catch (e: Exception) {
            loadError = e.message
            null
        }
    }

    /** Validate a login code locally, before any network round trip. */
    fun checkLoginCode(raw: String): InputCheck? {
        if (!ensureLoaded()) return null
        return try {
            app.tgcloud.drive.bridge.ffi.`checkLoginCode`(raw)
        } catch (t: Throwable) {
            loadError = "checkLoginCode: ${t.javaClass.simpleName}: ${t.message}"
            null
        }
    }

    /** Map a Telegram error onto the retry-policy vocabulary used in Rust. */
    suspend fun classifyTelegramError(code: Int, name: String, value: UInt?): ClassificationDto? {
        if (!ensureLoaded()) return null
        return app.tgcloud.drive.bridge.ffi.`classifyTelegramError`(code, name, value)
    }

    private fun ensureLoaded(): Boolean {
        loadNative()
        return nativeLoaded
    }

    /**
     * Diagnostics snapshot for the home screen: proves whether the native
     * library is actually present before blaming anything else.
     */
    fun nativeStatusLine(): String =
        if (nativeLoaded) "native: loaded"
        else "native: NOT loaded" + (loadError?.let { " ($it)" } ?: "")
}
