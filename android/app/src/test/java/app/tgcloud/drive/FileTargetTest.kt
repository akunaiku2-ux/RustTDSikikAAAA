package app.tgcloud.drive

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Test

/**
 * A file is fetched from the channel it is in, not the one selected now.
 *
 * The bug this pins: the library stored only `channelId`, so a download had to use
 * whatever channel was currently selected. Upload to A, switch to B, download the
 * file from A — and the app would report it missing, which is indistinguishable
 * from the file actually being lost.
 */
class FileTargetTest {

    private fun file(channel: Long, hash: Long) = DriveFile(
        manifestJson = "{}",
        name = "holiday.mp4",
        totalBytes = 100,
        wholeSha256 = "aaaa",
        uploadedParts = 1,
        totalParts = 1,
        channelId = channel,
        accessHash = hash,
        recordedAtMillis = 0,
    )

    @Test
    fun theTargetComesFromTheFileNotFromASelection() {
        val target = file(111, 222).target()
        assertEquals(111L, target.channelId)
        assertEquals(222L, target.accessHash)
    }

    @Test
    fun twoFilesInDifferentChannelsHaveDifferentTargets() {
        assertNotEquals(file(1, 10).target(), file(2, 20).target())
    }

    @Test
    fun theAccessHashIsPartOfTheIdentityNotDecoration() {
        // Same channel, different login: Telegram issues a different access hash and
        // the old one stops working. The record must carry the one that does.
        assertNotEquals(file(1, 10).target(), file(1, 11).target())
    }
}
