package app.tgcloud.drive

/**
 * One file in the drive, as the app remembers it.
 *
 * Everything here comes from the manifest that was written *before* the first part
 * went up. That ordering is why this record can be trusted at all: a file only
 * appears in the drive because its index was stored first, so there is no state
 * where the list shows something that cannot be fetched.
 *
 * [uploadedParts] and [totalParts] are both here on purpose. A half-uploaded file
 * is a real state — the parts exist, the rest is missing — and hiding it until it
 * is complete would mean the user cannot resume the one upload that needs resuming.
 */
data class DriveFile(
    val manifestJson: String,
    val name: String,
    val totalBytes: Long,
    val wholeSha256: String,
    val uploadedParts: Int,
    val totalParts: Int,
    val channelId: Long,
    /** Half of Telegram's address for the channel holding these parts. */
    val accessHash: Long,
    /** When this upload was first recorded, for a stable order. */
    val recordedAtMillis: Long,
) {
    val isComplete: Boolean get() = uploadedParts >= totalParts && totalParts > 0

    /** Where this file's parts live, independent of what is selected now. */
    fun target(): app.tgcloud.drive.bridge.ffi.UploadTarget =
        app.tgcloud.drive.bridge.ffi.UploadTarget(channelId = channelId, accessHash = accessHash)

    /** One line for a list row: what it is, and whether it can be fetched back. */
    fun rowText(): String =
        "$name · ${humanBytes(totalBytes)} · " +
            if (isComplete) completeLabel else "$uploadedParts of $totalParts part(s)"

    /** What a completion means, spelled once so the list and the tests agree. */
    val completeLabel: String get() = "verified storage"
}

/**
 * Byte counts as a person reads them.
 *
 * Whole units only, and the unit is chosen so the number stays under 1000: "1.4 MB"
 * is useful, "1468006 B" makes a person do arithmetic to answer "is this the file I
 * meant".
 *
 * Decimal units, not binary: the label says MB, and 1.4 MB here means 1,400,000
 * bytes. Saying MB and meaning MiB is a small lie that shows up as a size mismatch
 * with every other program on the phone.
 */
internal fun humanBytes(bytes: Long): String {
    if (bytes < 0) return "0 B"
    if (bytes < 1_000) return "$bytes B"
    val units = listOf("kB", "MB", "GB", "TB")
    var value = bytes / 1_000.0
    var unit = 0
    // Promote on the *rounded* value, not the raw one. 999,999,999 divides to
    // 999.999999 MB, which passes a plain `>= 1000` test and then prints as
    // "1000 MB" — a size that reads as a thousand of the smaller unit, which is
    // exactly what a reader assumes the code got wrong.
    while (unit < units.lastIndex && roundsTo(value) >= 1_000) {
        value /= 1_000.0
        unit += 1
    }
    // One decimal below 100, none above: "1.4 MB" but "512 MB", because a decimal
    // on a three-digit number is precision nobody asked for.
    val text = if (value >= 100) "%.0f".format(value) else "%.1f".format(value)
    return "$text ${units[unit]}"
}

/** The same rounding the label uses, so promotion and display cannot disagree. */
private fun roundsTo(value: Double): Double =
    if (value >= 100) "%.0f".format(value).toDouble() else "%.1f".format(value).toDouble()
