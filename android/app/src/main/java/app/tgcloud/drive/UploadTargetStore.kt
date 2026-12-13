package app.tgcloud.drive

import android.content.Context
import android.content.SharedPreferences
import app.tgcloud.drive.bridge.ffi.UploadTarget

/**
 * The chosen upload channel, kept across a process death.
 *
 * It has to be persisted for one plain reason: the picker's choice lives in
 * Activity memory, and Android destroys activities in the background routinely.
 * The user picked a channel, the process died, the app came back at "Signed in"
 * with the choice gone (device report R15).
 *
 * **Why this is not the "ids are session-bound, keep them in memory" rule being
 * broken.** `access_hash` belongs to the login that fetched it. A stored hash
 * from an older session is not a secret and not dangerous — it is *stale*, and
 * Telegram rejects it. So the value is kept with the account it was fetched
 * under (cheap to check) and, more importantly, [consume] hands it out exactly
 * once: a target that lived through the process is used and then forgotten, and
 * the next pick re-fetches it from `get_dialogs`. A stale hash can then cause one
 * failed call that says "pick the channel again", never a wrong upload.
 */
object UploadTargetStore {

    private const val FILE = "tgcloud_target"
    private const val KEY_ID = "channel_id"
    private const val KEY_HASH = "access_hash"
    private const val KEY_TITLE = "title"
    private const val KEY_ACCOUNT = "account_id"

    /**
     * May a target stored under [storedAccount] be restored for [accountId]?
     *
     * Pure, so the rule is testable without Android. A target with no recorded
     * account is allowed: it was saved by a build that did not record one, and
     * `access_hash` staleness is handled by the one-use rule, not by this check.
     * A *different* account is a refusal — that hash belongs to another login and
     * using it would upload to the wrong place rather than fail.
     */
    fun matchesAccount(storedAccount: String, accountId: String?): Boolean =
        storedAccount.isEmpty() || accountId == null || storedAccount == accountId

    private fun prefs(context: Context): SharedPreferences =
        context.applicationContext.getSharedPreferences(FILE, Context.MODE_PRIVATE)

    /** Remember a choice made in the picker. */
    fun save(context: Context, target: UploadTarget, title: String, accountId: String?) {
        prefs(context).edit()
            .putLong(KEY_ID, target.channelId)
            .putLong(KEY_HASH, target.accessHash)
            .putString(KEY_TITLE, title)
            .putString(KEY_ACCOUNT, accountId.orEmpty())
            .apply()
    }

    /**
     * Take the stored target, if any, and forget it.
     *
     * Returns null when the stored target was fetched under a different account
     * than [accountId] — a different login means a different `access_hash`, and
     * restoring someone else's would be a wrong upload rather than a stale one.
     */
    fun consume(context: Context, accountId: String?): Restored? {
        val p = prefs(context)
        val id = p.getLong(KEY_ID, 0L)
        if (id == 0L) return null
        val storedAccount = p.getString(KEY_ACCOUNT, "").orEmpty()
        val hash = p.getLong(KEY_HASH, 0L)
        val title = p.getString(KEY_TITLE, "").orEmpty()
        // One use only, whatever the outcome: a hash is cheap to re-fetch and
        // expensive to trust twice.
        p.edit().clear().apply()
        if (!matchesAccount(storedAccount, accountId)) return null
        return Restored(UploadTarget(channelId = id, accessHash = hash), title)
    }

    /** Forget the choice, e.g. when the picker is reopened. */
    fun clear(context: Context) {
        prefs(context).edit().clear().apply()
    }

    data class Restored(val target: UploadTarget, val title: String)
}
