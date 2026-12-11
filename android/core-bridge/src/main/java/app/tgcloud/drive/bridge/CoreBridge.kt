package app.tgcloud.drive.bridge

/**
 * Thin wrapper over the Rust core (UniFFI). F0 skeleton: native library
 * is packaged but not yet called. F4 wires generated bindings here.
 * No business logic lives in Kotlin (see docs/ARCHITECTURE.md §11.3).
 */
object CoreBridge {
    /** Bridge ABI version; must match tg-ffi BRIDGE_VERSION. */
    const val BRIDGE_VERSION: Int = 1

    /** True once the native library has been loaded successfully. */
    @Volatile
    var nativeLoaded: Boolean = false
        private set

    fun loadNative() {
        if (nativeLoaded) return
        try {
            System.loadLibrary("tg_ffi")
            nativeLoaded = true
        } catch (t: Throwable) {
            nativeLoaded = false
        }
    }
}
