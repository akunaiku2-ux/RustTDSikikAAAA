package app.tgcloud.drive

/**
 * One upload as it is handed to the library.
 *
 * A name, a size, a digest, and a count of parts that have message ids: everything
 * needed to say whether a file is fully stored, and nothing that only exists for the
 * duration of one upload.
 *
 * Deliberately **not** a file path. The sealed copy lives in the app's cache, which
 * the system may clear at any time; a library row that pointed at it would break the
 * moment the cache was trimmed. A download re-assembles from Telegram instead, which
 * is the only source that survives.
 */
data class UploadRecord(
    val manifestJson: String,
    val name: String,
    val totalBytes: Long,
    val wholeSha256: String,
    val uploadedParts: Int,
    val totalParts: Int,
    val channelId: Long,
) {
    /** One line for a screen: what is stored, and how far it got. */
    fun describe(): String =
        "$name — $uploadedParts of $totalParts part(s), $totalBytes bytes" +
            if (uploadedParts == totalParts && totalParts > 0) " (complete)" else " (incomplete)"
}
