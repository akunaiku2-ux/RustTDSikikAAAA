package app.tgcloud.drive

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * What the stored-manifest line says.
 *
 * The distinction that matters: "complete" and "incomplete" must never look the
 * same, because an incomplete upload is a file whose bytes are on Telegram with no
 * way to know whether all of them arrived.
 */
class ManifestEntryTextTest {

    private fun entry(uploaded: Int, total: Int) = UploadManifestStore.Entry(
        manifestJson = "{}",
        name = "holiday.mp4",
        totalBytes = 6_291_456,
        wholeSha256 = "abc123",
        uploadedParts = uploaded,
        totalParts = total,
        sealedPath = "/cache/holiday.tgce",
        channelId = 1234,
    )

    @Test
    fun anIncompleteUploadSaysHowFarItGot() {
        val text = entry(3, 12).describe()
        assertTrue(text, text.contains("3 of 12"))
        assertTrue(text, text.contains("incomplete"))
        assertTrue(text, text.contains("6291456"))
    }

    @Test
    fun aCompleteUploadSaysSoAndNotIncomplete() {
        val text = entry(12, 12).describe()
        assertTrue(text, text.contains("complete"))
        assertFalse("a complete upload must not also read as incomplete",
            text.contains("incomplete"))
    }

    @Test
    fun theNameIsShownBecauseMoreThanOneFileWillExist() {
        assertTrue(entry(1, 2).describe().startsWith("holiday.mp4"))
    }

    @Test
    fun noDigestOrPathLeaksIntoTheLine() {
        // The line is for a screen; the digest and the cache path are for the code.
        val text = entry(1, 2).describe()
        assertFalse(text, text.contains("abc123"))
        assertFalse(text, text.contains("/cache/"))
    }
}
