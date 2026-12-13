package app.tgcloud.drive.bridge

/**
 * Which stored account id a launch should open, decided as a pure function so it
 * can be tested on the JVM without a device, a database or the native library.
 *
 * The rule: **exactly one real Telegram id** is restored. Several real ids are
 * refused, because a coin flip over whose messages to open is not a feature.
 *
 * The placeholder row (`local-default`) is not a candidate — it is debris from
 * the pre-D-048 build, has no Telegram session behind it, and cannot be opened.
 * Its presence next to one real id used to force a refusal, and the reason was
 * "refusing to guess": the app then asked for a login code on every cold start
 * while a perfectly good session sat in the database (D-049, device report R15).
 * Ignoring a row that cannot even be opened is not guessing.
 */
sealed interface SessionChoice {
    /** Nothing stored (fresh install) or only the placeholder row. */
    data object Fresh : SessionChoice

    /** Exactly one real id: open it. */
    data class Open(val accountId: String) : SessionChoice

    /** Ambiguous; the UI must not guess. */
    data class Refuse(val reason: String) : SessionChoice

    companion object {
        fun decide(stored: List<String>, placeholder: String): SessionChoice {
            // `distinct()`: the same id stored twice is one account, not two.
            // Without it a duplicated row reads as "several accounts, must be
            // chosen" and the app refuses to restore a session it owns.
            val candidates = stored.filter { it != placeholder }.distinct()
            return when {
                candidates.isEmpty() -> Fresh
                candidates.size == 1 -> Open(candidates.single())
                else -> Refuse(
                    "several stored accounts (${candidates.joinToString(", ")}); " +
                        "the account must be chosen"
                )
            }
        }
    }
}
