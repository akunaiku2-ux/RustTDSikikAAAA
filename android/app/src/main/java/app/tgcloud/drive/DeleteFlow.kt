package app.tgcloud.drive

import android.content.Context
import android.util.Log
import app.tgcloud.drive.bridge.CoreBridge
import app.tgcloud.drive.bridge.ffi.DeleteRequest
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

/**
 * Remove a file from the drive.
 *
 * ## The order is the whole design
 *
 * The local record is deleted **first**, then the parts are deleted from Telegram.
 * That looks backwards — a failure in the second step leaves messages nobody points
 * at — and it is the only order that is recoverable:
 *
 * - Record first, parts second: a failed delete leaves unindexed messages in the
 *   channel. The user can go to the channel and delete them by hand. The drive is
 *   consistent, because the file is gone from the list.
 * - Parts first, record second: a failed record update leaves a row pointing at
 *   messages that no longer exist. The app then promises a file it cannot fetch, and
 *   there is nothing a user can do about it from inside the app.
 *
 * An orphaned message is a nuisance. A row that lies is a defect. So the nuisance
 * is chosen deliberately, and the UI says plainly when it happened instead of
 * pretending the delete was clean.
 *
 * ## Why two taps
 *
 * Deleting the parts of an encrypted file cannot be undone: the key is on this
 * device, and Telegram's copies are the only backup. There is no "restore" to offer,
 * so there is a confirmation instead.
 */
object DeleteFlow {

    private const val TAG = "TgCloudDelete"

    data class Result(
        /** The record is gone from the list. True in every path that reaches here. */
        val removedFromList: Boolean,
        /** Every part Telegram held is confirmed deleted. False is a real outcome. */
        val partsDeleted: Boolean,
        val name: String,
        val deletedParts: Int,
        val requestedParts: Int,
        val message: String,
    ) {
        fun lines(): List<String> = buildList {
            add(message)
            // The actionable fact, and it is only true when a delete was attempted:
            // "0 deleted" with no session means nothing was tried, which the message
            // already says.
            val leftover = requestedParts - deletedParts
            if (!partsDeleted && leftover > 0 && requestedParts > 0) {
                add(
                    "$name is gone from this device's list; $leftover message(s) may " +
                        "still be in the channel."
                )
            }
        }
    }

    suspend fun run(
        context: Context,
        file: DriveFile,
        onProgress: (String) -> Unit = {},
    ): Result = withContext(Dispatchers.IO) {
        // The file's own channel, not the current selection.
        val target = file.target()
        // The record is deleted even if there is no session: the alternative is a
        // row that can never be deleted because the session expired.
        val handle = CoreBridge.sessionHandle()
        if (handle == null) {
            DriveLibrary.remove(context, file.name)
            return@withContext Result(
                removedFromList = true,
                partsDeleted = false,
                name = file.name,
                deletedParts = 0,
                requestedParts = file.uploadedParts,
                message = "Removed ${file.name} from this device's list. " +
                    "No open session, so the ${file.uploadedParts} message(s) in the " +
                    "channel were left alone.",
            )
        }
        if (file.uploadedParts == 0) {
            DriveLibrary.remove(context, file.name)
            return@withContext Result(
                removedFromList = true,
                partsDeleted = true,
                name = file.name,
                deletedParts = 0,
                requestedParts = 0,
                message = "Removed ${file.name}, which never uploaded anything.",
            )
        }

        onProgress("Removing ${file.name} from the list…")
        DriveLibrary.remove(context, file.name)

        onProgress("Deleting ${file.uploadedParts} part(s) from the channel…")
        val outcome = try {
            handle.deleteParts(
                DeleteRequest(manifestJson = file.manifestJson, target = target)
            )
        } catch (t: Throwable) {
            Log.w(TAG, "delete failed after the record was removed", t)
            return@withContext Result(
                removedFromList = true,
                partsDeleted = false,
                name = file.name,
                deletedParts = 0,
                requestedParts = file.uploadedParts,
                message = "Removed ${file.name} from the list. The messages could not " +
                    "be deleted: ${describeFlowFailure(t)}",
            )
        }

        Result(
            removedFromList = true,
            partsDeleted = outcome.ok,
            name = file.name,
            deletedParts = outcome.deleted.toInt(),
            requestedParts = outcome.requested.toInt(),
            message = if (outcome.ok) {
                "Deleted ${file.name}: ${outcome.deleted} message(s) removed from the channel."
            } else {
                "Removed ${file.name} from the list. ${outcome.detail}"
            },
        )
    }
}
