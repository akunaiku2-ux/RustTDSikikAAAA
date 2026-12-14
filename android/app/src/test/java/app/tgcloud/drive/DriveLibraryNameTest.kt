package app.tgcloud.drive

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * The name a stored file gets on disk.
 *
 * Two uploads can share a display name — "photo.jpg" taken twice is two files —
 * so the name must not be the identity. It also has to stay recognisable: an
 * eight-digit prefix plus the original name is something a person can find in a
 * folder, unlike a bare digest.
 */
class DriveLibraryNameTest {

    private fun file(name: String, sha: String) = DriveFile(
        manifestJson = "{}",
        name = name,
        totalBytes = 1000,
        wholeSha256 = sha,
        uploadedParts = 1,
        totalParts = 1,
        channelId = 7,
        accessHash = 99,
        recordedAtMillis = 0,
    )

    @Test
    fun theSameNameWithDifferentBytesIsADifferentFileOnDisk() {
        val a = DriveLibrary.downloadName(file("photo.jpg", "aaaa1111bbbb"))
        val b = DriveLibrary.downloadName(file("photo.jpg", "cccc2222dddd"))
        assertNotEquals("two uploads of the same name must not overwrite one another", a, b)
    }

    @Test
    fun theOriginalNameIsStillReadableInTheStoredOne() {
        val name = DriveLibrary.downloadName(file("holiday video.mp4", "abcd1234ffff"))
        assertTrue(name, name.contains("holiday"))
        assertTrue(name, name.endsWith(".mp4"))
    }

    @Test
    fun spacesAndPunctuationCannotEscapeTheDirectory() {
        val name = DriveLibrary.downloadName(file("../../etc/passwd", "12345678"))
        assertFalse("no path separator may survive", name.contains("/"))
        assertFalse("no parent-directory hop may survive", name.contains(".."))
        assertTrue("it is still recognisable", name.contains("passwd"))
        // The first version only replaced characters outside the allowed set, and
        // `.` is allowed — so "../../etc/passwd" became "12345678-.._.._etc_passwd".
        // Harmless inside one directory, and a trap for the next place that builds
        // a path from it, so `..` is collapsed explicitly.
        // Exactly the collapsed form: ".." replaced, "/" replaced, the rest kept.
        assertEquals("12345678-____etc_passwd", name)
    }

    @Test
    fun aMissingDigestStillProducesAStableDistinctName() {
        val one = DriveLibrary.downloadName(file("notes.txt", ""))
        val two = DriveLibrary.downloadName(file("notes.txt", ""))
        assertEquals("the same input must give the same name", one, two)
        assertNotEquals(
            "different names must not collide when the digest is absent",
            one,
            DriveLibrary.downloadName(file("other.txt", "")),
        )
    }

    @Test
    fun aLongNameIsTruncatedRatherThanFailingTheWrite() {
        // 8 hex digits, a dash, and at most 60 characters of name: 69 bytes, well
        // inside the 255-byte limit most filesystems enforce.
        val long = "x".repeat(500) + ".bin"
        val name = DriveLibrary.downloadName(file(long, "99999999"))
        assertEquals("must fit a filesystem name", 69, name.length)
        assertTrue("the digest prefix stays", name.startsWith("99999999-"))
        assertFalse("the massive tail is gone", name.length > 100)
    }
}
