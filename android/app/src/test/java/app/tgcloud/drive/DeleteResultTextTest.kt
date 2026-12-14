package app.tgcloud.drive

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * What a deletion says it did.
 *
 * The failure this guards is the comfortable one: reporting "deleted" after the
 * local record was removed and the channel was never touched. The record going away
 * is the guaranteed part; the messages are the part that can fail, and the two are
 * reported separately because they mean different things to the user.
 */
class DeleteResultTextTest {

    private fun result(
        partsDeleted: Boolean,
        deleted: Int,
        requested: Int,
    ) = DeleteFlow.Result(
        removedFromList = true,
        partsDeleted = partsDeleted,
        name = "holiday.mp4",
        deletedParts = deleted,
        requestedParts = requested,
        message = if (partsDeleted) {
            "Deleted holiday.mp4: $deleted message(s) removed from the channel."
        } else {
            "Removed holiday.mp4 from the list."
        },
    )

    @Test
    fun aCleanDeleteSaysNothingIsLeftBehind() {
        val lines = result(partsDeleted = true, deleted = 9, requested = 9).lines()
        assertTrue(lines.first(), lines.first().contains("9 message(s) removed"))
        assertFalse(
            "a clean delete must not warn about leftovers",
            lines.any { it.contains("may still be in the channel") }
        )
    }

    @Test
    fun aPartialDeleteNamesHowManyMessagesRemain() {
        val lines = result(partsDeleted = false, deleted = 6, requested = 9).lines()
        assertTrue(lines.any { it.contains("3 message(s) may still be in the channel") })
        assertTrue(lines.any { it.contains("gone from this device's list") })
    }

    @Test
    fun nothingToDeleteIsNotAFailure() {
        // A file that never uploaded has no messages; calling that a failure would
        // teach the user to ignore the warning that matters.
        val lines = result(partsDeleted = true, deleted = 0, requested = 0).lines()
        assertFalse(lines.any { it.contains("may still be in the channel") })
    }

    @Test
    fun everyResultSaysSomething() {
        listOf(
            result(partsDeleted = true, deleted = 1, requested = 1),
            result(partsDeleted = false, deleted = 0, requested = 4),
            result(partsDeleted = false, deleted = 0, requested = 0),
        ).forEach { r ->
            assertTrue(r.lines().first().isNotBlank())
        }
    }
}
