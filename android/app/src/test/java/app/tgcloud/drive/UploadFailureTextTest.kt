package app.tgcloud.drive

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * A failed upload has to say something a person can act on.
 *
 * The failure mode this guards against is Telegram's own identifiers leaking to
 * the screen: "FILE_PART_INVALID" is not advice, and it hides whether the fix is
 * "wait", "sign in again" or "pick another channel".
 */
class UploadFailureTextTest {

    @Test
    fun floodWaitBecomesAnInstructionToWait() {
        val text = describeUploadFailure("FLOOD_WAIT_42")
        assertTrue(text.contains("rate-limit", ignoreCase = true))
        assertTrue(text.contains("retry", ignoreCase = true))
    }

    @Test
    fun missingAuthAsksForASignIn() {
        val text = describeUploadFailure("AUTH_KEY_UNREGISTERED")
        assertTrue(text.contains("sign in", ignoreCase = true))
    }

    @Test
    fun notAllowedToPostPointsAtTheChannelChoice() {
        val text = describeUploadFailure("CHAT_WRITE_FORBIDDEN")
        assertTrue(text.contains("channel", ignoreCase = true))
        assertTrue(text.contains("another", ignoreCase = true))
    }

    @Test
    fun aBlankReasonStillSaysSomething() {
        val text = describeUploadFailure("")
        assertTrue(text.isNotBlank())
        assertTrue(text.endsWith("."))
    }

    @Test
    fun noRawRpcIdentifierAppearsInTheSentence() {
        val cases = listOf(
            "FLOOD_WAIT_42",
            "AUTH_KEY_UNREGISTERED",
            "CHAT_WRITE_FORBIDDEN",
            "FILE_PART_INVALID",
            "CHANNEL_PRIVATE",
            "FILE_TOO_BIG",
        )
        for (raw in cases) {
            val text = describeUploadFailure(raw)
            assertFalse("$raw leaked into: $text", text.contains(raw))
        }
    }

    @Test
    fun theNullCaseIsHandledLikeTheBlankCase() {
        assertEquals(describeUploadFailure(""), describeUploadFailure(null))
    }

    @Test
    fun aVerifiedReportMentionsBothByteCountsAndTheMessage() {
        val report = UploadRoundTrip.Report(
            ok = true,
            bytesUploaded = 200_123,
            bytesDownloaded = 200_123,
            localSha256 = "abcdef0123456789",
            remoteSha256 = "abcdef0123456789",
            messageId = 4711,
            detail = "bytes match",
        )
        val line = report.line()
        assertTrue(line.contains("200123"))
        assertTrue(line.contains("abcdef012345"))
        assertTrue(line.contains("4711"))
        assertFalse(line.contains("NOT verified"))
    }

    @Test
    fun aFailedReportShowsBothDigestsSoAMismatchIsVisible() {
        val report = UploadRoundTrip.Report(
            ok = false,
            bytesUploaded = 10,
            bytesDownloaded = 0,
            localSha256 = "aaaa1111",
            remoteSha256 = "bbbb2222",
            messageId = 0,
            detail = "MISMATCH",
        )
        val line = report.line()
        assertTrue(line.contains("NOT verified"))
        assertTrue(line.contains("aaaa1111"))
        assertTrue(line.contains("bbbb2222"))
    }

    @Test
    fun anEmptyDigestDoesNotPrintAsBlank() {
        val report = UploadRoundTrip.Report(
            ok = false,
            bytesUploaded = 0,
            bytesDownloaded = 0,
            localSha256 = "",
            remoteSha256 = "",
            messageId = 0,
            detail = "no channel",
        )
        assertTrue(report.line().contains("—"))
    }
}
