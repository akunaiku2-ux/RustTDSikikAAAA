package app.tgcloud.drive

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.pm.PackageInstaller
import android.util.Log

/**
 * The outcome of an in-place install, delivered *after* the screen has moved on.
 *
 * Android reports the result of a `PackageInstaller` session to the
 * `PendingIntent` it was committed with, once the system dialog is done — long
 * after [UpdateInstaller.install] returned. Nothing in the app read that intent,
 * so the screen could only ever say "Installing…": a request, never a result. For
 * an update that Android rejects — a versionCode that did not rise, a changed
 * signature — the user saw the app come back unchanged with no explanation.
 *
 * The receiver writes the sentence to [Store]; the UI reads it on the next start
 * and on resume. A value is read *and cleared*, so a message is shown once: a
 * stale "Install failed" describing something already past is worse than silence.
 */
class InstallResultReceiver : BroadcastReceiver() {

    override fun onReceive(context: Context, intent: Intent) {
        // Delivered inside a PendingIntent, so the action is whatever the sender
        // chose — it is not a signal, and filtering on it would drop the result.
        val status = intent.getIntExtra(
            PackageInstaller.EXTRA_STATUS,
            PackageInstaller.STATUS_FAILURE,
        )
        val text = UpdateInstaller.statusText(status)
        val detail = intent.getStringExtra(PackageInstaller.EXTRA_STATUS_MESSAGE)
        Log.i(TAG, "install status=$status: $text ${detail ?: ""}")
        Store.write(context, text)
    }

    private companion object {
        const val TAG = "TgCloudUpdate"
    }

    /** One sentence, written by the receiver, read once by the screen. */
    object Store {
        private const val FILE = "tgcloud_install"
        private const val KEY = "last_result"

        fun write(context: Context, text: String) {
            context.applicationContext
                .getSharedPreferences(FILE, Context.MODE_PRIVATE)
                .edit()
                .putString(KEY, text)
                .apply()
        }

        /**
         * The last result, or null.
         *
         * Consumed rather than peeked: the screen has no way to know when the
         * sentence stops being news.
         */
        fun consume(context: Context): String? {
            val prefs = context.applicationContext
                .getSharedPreferences(FILE, Context.MODE_PRIVATE)
            val text = prefs.getString(KEY, null) ?: return null
            prefs.edit().remove(KEY).apply()
            return text
        }
    }
}
