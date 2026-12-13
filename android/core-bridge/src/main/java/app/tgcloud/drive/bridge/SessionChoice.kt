package app.tgcloud.drive.bridge

/**
 * Which stored account id a launch should open, decided as a pure function so it
 * can be tested on the JVM without a device, a database or the native library.
 *
 * The rule is deliberately conservative: **one** candidate is restored, anything
 * else is refused with a reason. Restoring "one of several" would be a coin flip
 * over someone's messages, and opening the placeholder while a real row exists
 * would restore debris instead of the account (D-046).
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
            val candidates = stored.filter { it != placeholder }
            return when {
                candidates.isEmpty() -> Fresh
                placeholder in stored -> Refuse(
                    "two stored sessions (${stored.joinToString(", ")}); " +
                        "refusing to guess which one to open"
                )
                candidates.size == 1 -> Open(candidates.single())
                else -> Refuse(
                    "several stored accounts (${candidates.joinToString(", ")}); " +
                        "the account must be chosen"
                )
            }
        }
    }
}
