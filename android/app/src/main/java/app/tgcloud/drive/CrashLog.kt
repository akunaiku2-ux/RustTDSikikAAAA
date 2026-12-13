package app.tgcloud.drive

import android.content.Context
import java.io.File
import java.io.PrintWriter
import java.io.StringWriter
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale

/**
 * Last-resort crash capture: an uncaught exception is written to a file in the
 * app's own directory before the process dies.
 *
 * Why this exists: a debug APK installed on a phone has no attached debugger and
 * the user should not have to run `adb logcat` to tell us what happened. The
 * first real-device run produced a force close on "Continue" with no
 * information at all, which is exactly the situation this class removes.
 *
 * Rules it follows:
 * * **No secrets, ever.** The stack trace is written; the phone number, code and
 *   password are not part of it, and the log file is never uploaded anywhere.
 * * **Best effort.** If writing fails (read-only storage, no space), the
 *   original crash still propagates; nothing here swallows it silently.
 * * **Bounded.** Only the newest file is kept, capped at 64 KiB, so a crash loop
 *   cannot fill the device.
 */
object CrashLog {
    private const val FILE_NAME = "last-crash.txt"
    private const val MAX_BYTES = 64 * 1024

    @Volatile
    private var installed = false

    /** Install once, from `Application.onCreate` or the activity's `onCreate`. */
    fun install(context: Context) {
        if (installed) return
        installed = true
        val appContext = context.applicationContext
        val previous = Thread.getDefaultUncaughtExceptionHandler()
        Thread.setDefaultUncaughtExceptionHandler { thread, throwable ->
            runCatching { write(appContext, thread, throwable) }
            // Always hand the crash to the platform: swallowing it would turn a
            // visible crash into a frozen app.
            previous?.uncaughtException(thread, throwable)
        }
    }

    private fun write(context: Context, thread: Thread, throwable: Throwable) {
        val stack = StringWriter()
        PrintWriter(stack).use { writer ->
            writer.println("time: ${SimpleDateFormat("yyyy-MM-dd HH:mm:ss", Locale.US).format(Date())}")
            writer.println("thread: ${thread.name}")
            writer.println("device: ${android.os.Build.MANUFACTURER} ${android.os.Build.MODEL} / API ${android.os.Build.VERSION.SDK_INT}")
            writer.println("abi: ${android.os.Build.SUPPORTED_ABIS.joinToString(",")}")
            writer.println("bridge loaded: ${app.tgcloud.drive.bridge.CoreBridge.nativeLoaded}")
            writer.println("bridge error: ${app.tgcloud.drive.bridge.CoreBridge.loadError ?: "(none)"}")
            writer.println()
            throwable.printStackTrace(writer)
        }
        var text = stack.toString()
        if (text.length > MAX_BYTES) {
            text = text.substring(0, MAX_BYTES) + "\n… truncated\n"
        }
        File(context.filesDir, FILE_NAME).writeText(text)
    }

    /** Path of the crash file, or null when there is none. */
    fun fileOrNull(context: Context): File? =
        File(context.filesDir, FILE_NAME).takeIf { it.exists() }

    /** The captured crash text, or null when the app has not crashed. */
    fun readOrNull(context: Context): String? =
        fileOrNull(context)?.let { runCatching { it.readText() }.getOrNull() }

    /**
     * One-line summary for the diagnostics screen, so the *reason* the native
     * library refused to load is visible even when no crash file exists.
     */
    fun summary(context: Context): String =
        fileOrNull(context)?.let { "crash log: ${it.length()} B" } ?: "crash log: none"

    /** Clear it after the user has seen or shared it. */
    fun clear(context: Context) {
        runCatching { File(context.filesDir, FILE_NAME).delete() }
    }
}
