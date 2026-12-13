package app.tgcloud.drive

import android.app.Application
import app.tgcloud.drive.bridge.CoreBridge

/**
 * Application entry point.
 *
 * Its one job on Android is to make the native library load **once, off the UI
 * thread's critical path, before any screen runs**. Loading `libtg_ffi.so`
 * (~19 MB, JNA-backed) in a click handler on the Compose thread was the first
 * real-device crash: the load is slow and does not belong in a frame.
 *
 * `onCreate` still runs on the main thread (Android requires it), but it runs
 * before the first frame, so a slow load shows a blank window instead of a
 * frozen one — and every later call is already warm.
 */
class TgCloudApplication : Application() {
    override fun onCreate() {
        super.onCreate()
        // Capture crashes before any UI exists, so a failure during startup is
        // also written to a file the user can read or share.
        CrashLog.install(this)
        CoreBridge.initialize(this)
    }
}
