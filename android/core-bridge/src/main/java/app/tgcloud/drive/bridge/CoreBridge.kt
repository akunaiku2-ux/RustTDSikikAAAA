package app.tgcloud.drive.bridge

import app.tgcloud.drive.bridge.ffi.BridgeError
import app.tgcloud.drive.bridge.ffi.CoreStatus
import app.tgcloud.drive.bridge.ffi.ClassificationDto
import app.tgcloud.drive.bridge.ffi.RangePlanDto
import app.tgcloud.drive.bridge.ffi.classifyTelegramError
import app.tgcloud.drive.bridge.ffi.coreStatus
import app.tgcloud.drive.bridge.ffi.ping

/**
 * Thin wrapper over the Rust core (UniFFI). No business logic lives in Kotlin
 * (docs/ARCHITECTURE.md §11.3): this class only loads the native library and
 * forwards calls, so the Compose layer never touches `System.loadLibrary` or
 * the generated `ffi` package directly.
 *
 * The generated bindings (`app.tgcloud.drive.bridge.ffi.Bindings.kt`) are
 * produced by `scripts/gen-kotlin-bindings.sh` from the same `uniffi` version
 * compiled into the .so; a mismatch fails loudly with "UniFFI API checksum
 * mismatch" rather than misbehaving silently.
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
            // Message only: load failures are never credentials, and the UI
            // needs something to show on devices where the ABI is wrong.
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
    suspend fun ping(): Int? {
        if (!ensureLoaded()) return null
        return ping()
    }

    /** Core status for the home screen; null when the core is unavailable. */
    suspend fun coreStatus(): CoreStatus? {
        if (!ensureLoaded()) return null
        return try {
            coreStatus()
        } catch (e: BridgeError) {
            // core_status takes no inputs today; surface rather than hide a
            // contract break.
            loadError = e.message
            null
        }
    }

    /** Byte-range → download-iterator settings, computed in Rust. */
    suspend fun rangePlan(offset: Long, length: Long, fileSize: Long): RangePlanDto? {
        if (!ensureLoaded()) return null
        return app.tgcloud.drive.bridge.ffi.rangePlan(
            offset.toULong(),
            length.toULong(),
            fileSize.toULong(),
        )
    }

    /** Map a Telegram error (code + name + optional value) onto the retry policy vocabulary. */
    suspend fun classifyTelegramError(code: Int, name: String, value: UInt?): ClassificationDto? {
        if (!ensureLoaded()) return null
        return classifyTelegramError(code, name, value)
    }

    private fun ensureLoaded(): Boolean {
        loadNative()
        return nativeLoaded
    }
}
