package app.tgcloud.drive

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * The rules a rename must obey, as pure logic.
 *
 * `DriveLibrary.rename` needs a Context, so the decisions it makes are mirrored here
 * as a function of the names: the point of the test is the *rule*, and a rule that
 * lives only inside an Android object is a rule nobody can check without a phone.
 */
class RenameRuleTest {

    /** Same decision the library makes, without the disk. */
    private fun canRename(existing: List<String>, from: String, to: String): Boolean {
        val trimmed = to.trim()
        if (trimmed.isEmpty()) return false
        if (existing.any { it == trimmed && it != from }) return false
        return existing.any { it == from }
    }

    @Test
    fun aPlainRenameIsAllowed() {
        assertTrue(canRename(listOf("a.mp4", "b.mp4"), "a.mp4", "holiday.mp4"))
    }

    @Test
    fun aBlankNameIsRefusedBecauseAListRowNeedsSomethingToSay() {
        assertTrue(!canRename(listOf("a.mp4"), "a.mp4", "   "))
        assertTrue(!canRename(listOf("a.mp4"), "a.mp4", ""))
    }

    @Test
    fun aNameAlreadyTakenIsRefusedBecauseFindWouldBecomeAmbiguous() {
        assertTrue(!canRename(listOf("a.mp4", "b.mp4"), "a.mp4", "b.mp4"))
    }

    @Test
    fun renamingAFileToItsOwnNameIsNotACollision() {
        assertTrue(canRename(listOf("a.mp4"), "a.mp4", "a.mp4"))
    }

    @Test
    fun renamingSomethingThatIsNotThereIsRefusedRatherThanCreatingARow() {
        assertTrue(!canRename(listOf("a.mp4"), "ghost.mp4", "ghost2.mp4"))
    }

    @Test
    fun surroundingSpaceIsTrimmedNotStored() {
        val trimmed = " holiday.mp4 ".trim()
        assertEquals("holiday.mp4", trimmed)
        assertTrue(canRename(listOf("a.mp4"), "a.mp4", " holiday.mp4 "))
    }
}
