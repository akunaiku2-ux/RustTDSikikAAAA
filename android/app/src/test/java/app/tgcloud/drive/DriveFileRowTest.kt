package app.tgcloud.drive

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * What a row in the file list says.
 *
 * The distinction that matters is complete versus incomplete: a half-uploaded file
 * is a real state whose parts are already on Telegram, and a list that showed it as
 * "stored" would let a person believe a file is safe when part of it is missing.
 */
class DriveFileRowTest {

    private fun file(uploaded: Int, total: Int, bytes: Long = 6_291_456) = DriveFile(
        manifestJson = "{}",
        name = "holiday.mp4",
        totalBytes = bytes,
        wholeSha256 = "cd22ea9a001a",
        uploadedParts = uploaded,
        totalParts = total,
        channelId = 7,
        accessHash = 99,
        recordedAtMillis = 1,
    )

    @Test
    fun aCompleteFileSaysItIsStoredAndNotStillUploading() {
        val row = file(9, 9).rowText()
        assertTrue(row, row.contains("verified storage"))
        assertFalse("a complete file must not read as a fraction", row.contains(" of "))
    }

    @Test
    fun anIncompleteFileShowsTheFractionBecauseItNeedsResuming() {
        val row = file(3, 9).rowText()
        assertTrue(row, row.contains("3 of 9 part(s)"))
        assertFalse("an incomplete file must not claim storage", row.contains("verified storage"))
    }

    @Test
    fun theRowCarriesTheNameAndAReadableSize() {
        val row = file(9, 9).rowText()
        assertTrue(row, row.startsWith("holiday.mp4"))
        assertTrue("a size a person can read, not raw bytes", row.contains("6.3 MB"))
        assertFalse("raw bytes belong in the screen, not the row", row.contains("6291456"))
    }

    @Test
    fun zeroPartsIsIncompleteRatherThanTriviallyComplete() {
        // A file recreated from a manifest with no parts is not stored; treating
        // 0 >= 0 as complete would label an empty record as a safe file.
        assertFalse(file(0, 0).isComplete)
        assertFalse(file(0, 0).rowText().contains("verified storage"))
    }

    @Test
    fun anOverCountedFileIsStillComplete() {
        // Resume can report the same part twice if a batch is retried; the file is
        // not broken by a count that reached the total.
        assertTrue(file(10, 9).isComplete)
    }
}
