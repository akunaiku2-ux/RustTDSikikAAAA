package app.tgcloud.drive

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * Where the line is, and that the line is said out loud.
 *
 * The failure this prevents is not "large files are unsupported" — it is a file just
 * over the line crashing the process before any message appears, which reads as a
 * broken app rather than a stated limit.
 */
class FileSizeLimitTest {

    @Test
    fun aFileAtTheLimitIsAccepted() {
        assertTrue(FileSizeLimit.accepts(FileSizeLimit.MAX_ONE_SHOT_BYTES))
    }

    @Test
    fun oneByteOverIsRefusedRatherThanAttempted() {
        assertFalse(FileSizeLimit.accepts(FileSizeLimit.MAX_ONE_SHOT_BYTES + 1))
    }

    @Test
    fun anEmptyFileIsRefusedHereNotLater() {
        // The caller has its own message for an empty pick; this just must not claim
        // a zero-byte file is within the limit and then produce nothing.
        assertFalse(FileSizeLimit.accepts(0))
        assertFalse(FileSizeLimit.accepts(-5))
    }

    @Test
    fun theLimitIsWellUnderTheTwoTimesMemoryRule() {
        // The peak during sealing is roughly twice the file size; 64 MB keeps it
        // near 130 MB, which a modest phone can hold with a session open.
        assertTrue(
            "limit must leave room for the copy on the Rust side",
            FileSizeLimit.MAX_ONE_SHOT_BYTES * 2 <= 256L * 1024 * 1024
        )
    }

    @Test
    fun theRefusalMakesClearTheLimitIsTheFallbackNotTheApp() {
        // The limit only applies when a provider will not say how large a file is.
        // A message that blamed the app would be wrong now that streamed sealing
        // exists, and would teach the user that large files are impossible when they
        // are not.
        val text = FileSizeLimit.refusal(1L * 1024 * 1024)
        assertTrue(text, text.contains("does not report a size"))
        assertTrue(text, text.contains("no such limit"))
    }

    @Test
    fun theRefusalNamesTheLimitAndTheReason() {
        // The numbers are decimal MB, because that is what humanBytes prints: 64 MiB
        // reads as "67.1 MB" and 300 MiB as "315 MB". Checked, not assumed — an
        // earlier version of this test asserted "64 MB" and would have been wrong.
        val text = FileSizeLimit.refusal(300L * 1024 * 1024)
        assertTrue(text, text.contains("315 MB"))
        assertTrue("names the limit", text.contains("67.1 MB"))
        assertTrue(
            "says the limit is the memory path, not the drive",
            text.contains("read into memory")
        )
    }
}
