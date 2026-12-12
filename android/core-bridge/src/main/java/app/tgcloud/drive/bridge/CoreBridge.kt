package app.tgcloud.drive.bridge

import app.tgcloud.drive.bridge.ffi.ClassificationDto
import app.tgcloud.drive.bridge.ffi.CoreStatus
import app.tgcloud.drive.bridge.ffi.RangePlanDto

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

    /** Core status for the home screen; null when the core is unavailable. */
    suspend fun coreStatus(): CoreStatus? {
        if (!ensureLoaded()) return null
        return app.tgcloud.drive.bridge.ffi.`coreStatus`()
    }

    /** Byte-range → download-iterator settings, computed in Rust. */
    suspend fun rangePlan(offset: ULong, length: ULong, fileSize: ULong): RangePlanDto? {
        if (!ensureLoaded()) return null
        return app.tgcloud.drive.bridge.ffi.`rangePlan`(offset, length, fileSize)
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
}
