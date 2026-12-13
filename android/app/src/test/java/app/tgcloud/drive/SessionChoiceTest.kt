package app.tgcloud.drive

import app.tgcloud.drive.bridge.SessionChoice
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * Which session a launch is allowed to restore.
 *
 * These cases exist because "pick something reasonable" is how a user's messages
 * get restored from the wrong account. The refusal cases matter as much as the
 * happy one.
 */
class SessionChoiceTest {

    private val placeholder = "local-default"

    @Test
    fun freshInstall_opensNothing() {
        assertEquals(SessionChoice.Fresh, SessionChoice.decide(emptyList(), placeholder))
    }

    @Test
    fun onlyThePlaceholderRow_isTreatedAsFresh() {
        // A row under the placeholder is what the pre-D-048 build wrote, and what
        // the D-040 probe left behind. It is not a reason to skip sign-in.
        assertEquals(SessionChoice.Fresh, SessionChoice.decide(listOf(placeholder), placeholder))
    }

    @Test
    fun oneRealAccount_isRestored() {
        assertEquals(
            SessionChoice.Open("6137268747"),
            SessionChoice.decide(listOf("6137268747"), placeholder)
        )
    }

    @Test
    fun placeholderPlusOneRealAccount_restoresTheRealOne() {
        // This case used to refuse (D-049), and the device showed what that cost:
        // two rows on the phone — the real session and its debris — meant every
        // cold start asked for a login code while a working session sat in the
        // database (R15). The placeholder has no Telegram session behind it, so
        // ignoring it is not guessing; opening it would be, and still is never
        // done.
        assertEquals(
            SessionChoice.Open("6137268747"),
            SessionChoice.decide(listOf(placeholder, "6137268747"), placeholder)
        )
    }

    @Test
    fun aRealAccountStoredTwice_isStillOneCandidate() {
        // A duplicate row must not look like two accounts.
        assertEquals(
            SessionChoice.Open("6137268747"),
            SessionChoice.decide(listOf("6137268747", "6137268747"), placeholder)
        )
    }

    @Test
    fun twoRealAccounts_areRefusedNotGuessed() {
        // A coin flip over whose messages to show is not a feature.
        val choice = SessionChoice.decide(listOf("6137268747", "555000111"), placeholder)
        assertTrue("got $choice", choice is SessionChoice.Refuse)
        assertTrue((choice as SessionChoice.Refuse).reason.contains("must be chosen"))
    }

    @Test
    fun theRefusalNeverLeaksTheSealKeyOrBytes() {
        // The reason is shown in the UI; it must contain ids (already public on
        // the diagnostics screen) and nothing else. Two real accounts is the
        // remaining refusal case.
        val choice = SessionChoice.decide(listOf("6137268747", "555000111"), placeholder)
        val reason = (choice as SessionChoice.Refuse).reason
        assertTrue(reason, reason.contains("6137268747"))
        assertTrue(reason, !reason.contains("seal") && !reason.contains("blob"))
    }
}
