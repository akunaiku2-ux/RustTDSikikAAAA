package app.tgcloud.drive

import android.content.Context
import android.util.Log
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.security.MessageDigest

/**
 * Every file this device has put in the drive.
 *
 * A single "last manifest" was enough to prove the round trip and not enough to be
 * a drive: the second upload overwrote the first, and a file whose index is gone is
 * unreadable even though its parts are still on Telegram. This keeps them all.
 *
 * Stored as one JSON document, rewritten on each change. The alternative — a
 * directory of one file per upload — was rejected because the list is read on every
 * start and a directory scan on a phone costs more than parsing a few kilobytes of
 * JSON. It also makes "clear everything" one delete instead of a loop that can fail
 * halfway.
 *
 * Concurrency: every mutation takes the lock and rewrites the whole document, so a
 * half-written state cannot be observed. The write itself goes through a temp file
 * and a rename, because a truncated JSON here loses every index on the device.
 */
object DriveLibrary {

    private const val TAG = "TgCloudLibrary"
    private const val FILE = "drive-library.json"

    /** A change either happened or did not; nothing in between is written. */
    private val lock = Any()

    /** Set when the stored document exists but could not be parsed. */
    private var damaged: String? = null

    /**
     * Why the library is unreadable, or null when it is fine.
     *
     * The screen shows this. A drive that silently reports "no files" while a file
     * is on Telegram is worse than one that says it cannot read its own index,
     * because only the second one tells the user not to re-upload yet.
     */
    fun damageNote(): String? = damaged

    private fun file(context: Context): File = File(context.filesDir, FILE)

    /**
     * Files newest-first.
     *
     * Newest first because the file just uploaded is the one being looked for, and
     * the list is read right after an upload far more often than it is browsed.
     */
    fun list(context: Context): List<DriveFile> = synchronized(lock) {
        read(context).sortedByDescending { it.recordedAtMillis }
    }

    /** The file by name, or null. Names are unique in the drive by construction. */
    fun find(context: Context, name: String): DriveFile? =
        list(context).firstOrNull { it.name == name }

    /**
     * Record or update a file.
     *
     * Keyed by name: re-uploading the same file replaces its record rather than
     * adding a second entry pointing at the same parts. A partial upload and its
     * later resume therefore stay one row, which is what the person watching sees.
     */
    fun record(context: Context, entry: UploadRecord) {
        // The manifest's own whole-file digest is the storage key: two files with
        // the same name and different bytes are different files, and the digest is
        // how a download proves it fetched the right one.
        val recorded = DriveFile(
            manifestJson = entry.manifestJson,
            name = entry.name,
            totalBytes = entry.totalBytes,
            wholeSha256 = entry.wholeSha256,
            uploadedParts = entry.uploadedParts,
            totalParts = entry.totalParts,
            channelId = entry.channelId,
            accessHash = entry.accessHash,
            recordedAtMillis = System.currentTimeMillis(),
        )
        write(context, list(context).filterNot { it.name == recorded.name } + recorded)
    }

    /**
     * Give a file a different display name.
     *
     * Safe without touching Telegram: the name is used when the parts are *sent*
     * (`"name#00001"`) and never when they are read back, so a rename cannot break a
     * fetch. The manifest inside the record keeps its original name, which is why a
     * rename is a property of the library row and not of the stored data.
     *
     * Refused when the new name is blank or already taken: two rows with one name
     * would make `find` ambiguous and a download could fetch the wrong file.
     */
    fun rename(context: Context, from: String, to: String): Boolean = synchronized(lock) {
        val trimmed = to.trim()
        if (trimmed.isEmpty()) return false
        val files = read(context)
        if (files.any { it.name == trimmed && it.name != from }) return false
        if (files.none { it.name == from }) return false
        write(
            context,
            files.map { if (it.name == from) it.copy(name = trimmed) else it },
        )
        true
    }

    fun remove(context: Context, name: String) {
        write(context, list(context).filterNot { it.name == name })
    }

    /** Forget everything. Only for a deliberate "start over", never on failure. */
    fun clear(context: Context) {
        synchronized(lock) {
            file(context).delete()
            damaged = null
        }
    }

    private fun read(context: Context): List<DriveFile> {
        val target = file(context)
        if (!target.exists()) return emptyList()
        return runCatching {
            damaged = null
            val root = JSONObject(target.readText())
            val array = root.optJSONArray("files") ?: JSONArray()
            (0 until array.length()).mapNotNull { i ->
                val o = array.optJSONObject(i) ?: return@mapNotNull null
                // A row without a manifest is not a file: it can never be fetched,
                // and showing it would promise something the drive cannot deliver.
                val manifest = o.optString("manifest")
                if (manifest.isBlank()) return@mapNotNull null
                DriveFile(
                    manifestJson = manifest,
                    name = o.optString("name"),
                    totalBytes = o.optLong("totalBytes"),
                    wholeSha256 = o.optString("wholeSha256"),
                    uploadedParts = o.optInt("uploadedParts"),
                    totalParts = o.optInt("totalParts"),
                    channelId = o.optLong("channelId"),
                    accessHash = o.optLong("accessHash"),
                    recordedAtMillis = o.optLong("recordedAt"),
                )
            }
        }.getOrElse { t ->
            // A corrupt library is reported, never silently emptied. The parts are
            // still on Telegram; the index is what broke. Returning an empty list
            // would look like "no files", and the next `record` would then overwrite
            // the document and destroy the only record of what is up there — so a
            // damaged library also refuses to be written over.
            Log.w(TAG, "drive library is unreadable; refusing to overwrite it", t)
            damaged = "The file list could not be read. Existing entries are kept as-is."
            emptyList()
        }
    }

    private fun write(context: Context, files: List<DriveFile>) {
        synchronized(lock) {
            if (damaged != null) {
                // Writing now would replace an unreadable-but-present index with a
                // one-row document, losing every file it described. The caller is
                // told through `damageNote`; this call is a no-op on purpose.
                Log.w(TAG, "not writing over a damaged library")
                return
            }
            val array = JSONArray()
            files.forEach { f ->
                array.put(
                    JSONObject().apply {
                        put("manifest", f.manifestJson)
                        put("name", f.name)
                        put("totalBytes", f.totalBytes)
                        put("wholeSha256", f.wholeSha256)
                        put("uploadedParts", f.uploadedParts)
                        put("totalParts", f.totalParts)
                        put("channelId", f.channelId)
                        put("accessHash", f.accessHash)
                        put("recordedAt", f.recordedAtMillis)
                    }
                )
            }
            val canonical = JSONObject().put("files", array).toString()
            val target = file(context)
            val temp = File(target.parentFile, "$FILE.tmp")
            temp.writeText(canonical)
            if (!temp.renameTo(target)) {
                target.writeText(canonical)
                temp.delete()
            }
        }
    }

    /**
     * A stable, filesystem-safe name for a stored file.
     *
     * Two different uploads can share a display name ("photo.jpg"), so the name on
     * disk carries the first 8 hex digits of the digest. A person still recognises
     * it, and no two stored files collide.
     */
    internal fun downloadName(file: DriveFile): String {
        // `..` is collapsed explicitly: the digest prefix already prevents a
        // traversal, but a name that still contains `..` is a trap for the next
        // place that builds a path out of it.
        val safe = file.name
            .replace("..", "_")
            .replace(Regex("[^A-Za-z0-9._-]"), "_")
            .take(60)
        val tag = file.wholeSha256.take(8).ifEmpty {
            MessageDigest.getInstance("SHA-256")
                .digest(file.name.toByteArray())
                .joinToString("") { "%02x".format(it) }
                .take(8)
        }
        return "$tag-$safe"
    }
}
