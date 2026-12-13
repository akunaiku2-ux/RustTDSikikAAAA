package app.tgcloud.drive

import app.tgcloud.drive.ui.describeListFailure
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * The picker's failure sentence.
 *
 * Two rules: the user must be able to act on it, and the raw RPC identifier must
 * never appear — "CHANNEL_PRIVATE" is not advice.
 */
class ChannelPickerTextTest {

    @Test
    fun aFloodWaitSaysToWait() {
        val s = describeListFailure("FLOOD_WAIT_X: too many requests")
        assertTrue(s, s.contains("rate-limiting"))
    }

    @Test
    fun aDeadSessionSaysToSignInAgain() {
        val s = describeListFailure("AUTH_KEY_UNREGISTERED")
        assertTrue(s, s.contains("Sign in again"))
        assertFalse("must not echo the raw RPC name", s.contains("AUTH_KEY_UNREGISTERED"))
    }

    @Test
    fun aNetworkDropSaysItWasTheNetwork() {
        val s = describeListFailure("connection timeout while reading")
        assertTrue(s, s.contains("network") || s.contains("Network"))
    }

    @Test
    fun anEmptyReasonStillGivesSomethingActionable() {
        val s = describeListFailure(null)
        assertTrue(s, s.isNotBlank())
        assertTrue(s, s.contains("try again", ignoreCase = true))
    }

    @Test
    fun anUnexpectedErrorDoesNotLeakInternals() {
        val s = describeListFailure("rpc error 400: CHANNEL_INVALID (caused by GetDialogs)")
        assertFalse(s, s.contains("CHANNEL_INVALID"))
        assertFalse(s, s.contains("GetDialogs"))
        assertTrue(s, s.contains("Try again"))
    }
}
