package app.tgcloud.drive

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * What a failed upload tells the user.
 *
 * Telegram's own identifiers are precise and useless to a person: "FILE_PART_INVALID"
 * does not say whether to wait, sign in again, or choose another channel. Each test
 * below is a case where the right action differs, so a generic "Upload failed" is a
 * real regression — it sends the user down the wrong path.
 */
class FlowFailureTextTest {

    private class Bridge(message: String) : Exception(message)

    @Test
    fun aFloodWaitSaysToWaitRatherThanToRetryImmediately() {
        val text = describeFlowFailure(Bridge("FLOOD_WAIT_42"))
        assertTrue(text, text.contains("rate-limiting"))
        assertTrue("the action must be to wait", text.contains("Wait"))
    }

    @Test
    fun anExpiredSessionSaysToSignInRatherThanToRetry() {
        val text = describeFlowFailure(Bridge("AUTH_KEY_UNREGISTERED"))
        assertTrue(text, text.contains("Sign in"))
    }

    @Test
    fun aForbiddenChannelSaysToPickAnotherOne() {
        assertTrue(describeFlowFailure(Bridge("CHAT_WRITE_FORBIDDEN")).contains("Pick another"))
        assertTrue(describeFlowFailure(Bridge("CHANNEL_PRIVATE")).contains("Pick another"))
    }

    @Test
    fun aChangedSourceSaysTheNextAttemptReseals() {
        val text = describeFlowFailure(Bridge("the file changed on disk"))
        assertTrue(text, text.contains("re-seals"))
    }

    @Test
    fun aDroppedNetworkSaysTheNextAttemptResumes() {
        assertTrue(describeFlowFailure(Bridge("network timeout")).contains("resumes"))
    }

    @Test
    fun telegramIdentifiersAndDigestsNeverReachTheUser() {
        // The sentence may explain the cause, but must not echo the raw code.
        val text = describeFlowFailure(Bridge("FLOOD_WAIT_42 sqlite session_revoked 0x8f2a"))
        assertFalse(text, text.contains("FLOOD_WAIT"))
        assertFalse(text, text.contains("0x8f2a"))
        assertFalse(text, text.contains("sqlite"))
    }

    @Test
    fun anUnknownFailureStillGivesOneActionableSentence() {
        val text = describeFlowFailure(Bridge("something odd"))
        assertTrue(text, text.contains("Try again"))
        assertEquals("no trailing newline or padding", text, text.trim())
    }

    @Test
    fun anEmptyMessageDoesNotProduceAnEmptySentence() {
        // Exception with no message at all: the fallback must still speak.
        assertTrue(describeFlowFailure(RuntimeException()).isNotBlank())
    }
}
