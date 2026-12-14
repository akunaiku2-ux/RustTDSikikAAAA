package app.tgcloud.drive

import android.content.Context
import org.json.JSONObject
import java.io.File

/**
 * The upload manifest for the file currently in the drive, kept across restarts.
 *
 * Why this matters more than it looks: the manifest is the **only** record of
 * which message holds which bytes. Part 7 of 40 at offset 3,670,016 lives in
 * message 1234 and nowhere else. If the manifest is lost, the file is not lost —
 * it is unreadable, scattered across forty messages with no index, which is worse
 * than an ordinary loss because the bytes are still on Telegram.
 *
 * So it is written to disk immediately after planning, and updated as parts land.
 * `tg-transfer` already carries `source_still_matches` so a resumed upload refuses
 * to continue against a file that changed on disk; this class only has to keep the
 * JSON and describe the file it belongs to.
 */
object UploadManifestStore {

    private const val FILE = "upload-manifest.json"

    /** Identifies one upload: its name, size, and the digest it must end at. */
    data class Entry(
        val manifestJson: String,
        val name: String,
        val totalBytes: Long,
        val wholeSha256: String,
        /** Parts that already carry a message id. */
        val uploadedParts: Int,
        val totalParts: Int,
        /** Sealed file on disk the manifest describes. */
        val sealedPath: String,
        val channelId: Long,
    ) {
        /** One line for the screen: what is stored, and how far it got. */
        fun describe(): String =
            "$name — $uploadedParts of $totalParts part(s), $totalBytes bytes" +
                if (uploadedParts == totalParts) " (complete)" else " (incomplete)"
    }

    private fun file(context: Context): File = File(context.filesDir, FILE)

    fun save(context: Context, entry: Entry) {
        val json = JSONObject().apply {
            put("manifest", entry.manifestJson)
            put("name", entry.name)
            put("totalBytes", entry.totalBytes)
            put("wholeSha256", entry.wholeSha256)
            put("uploadedParts", entry.uploadedParts)
            put("totalParts", entry.totalParts)
            put("sealedPath", entry.sealedPath)
            put("channelId", entry.channelId)
        }
        // Written to a temporary then renamed: a crash mid-write must not leave a
        // half-JSON file that parses as "no manifest" and silently drops the index
        // to a file that is already on Telegram.
        val target = file(context)
        val temp = File(target.parentFile, "$FILE.tmp")
        temp.writeText(json.toString())
        if (!temp.renameTo(target)) {
            target.writeText(json.toString())
            temp.delete()
        }
    }

    fun load(context: Context): Entry? = runCatching {
        val target = file(context)
        if (!target.exists()) return null
        val json = JSONObject(target.readText())
        Entry(
            manifestJson = json.getString("manifest"),
            name = json.getString("name"),
            totalBytes = json.getLong("totalBytes"),
            wholeSha256 = json.getString("wholeSha256"),
            uploadedParts = json.getInt("uploadedParts"),
            totalParts = json.getInt("totalParts"),
            sealedPath = json.getString("sealedPath"),
            channelId = json.getLong("channelId"),
        )
    }.getOrNull()

    fun clear(context: Context) {
        file(context).delete()
    }
}
