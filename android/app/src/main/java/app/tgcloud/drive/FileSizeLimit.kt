package app.tgcloud.drive

/**
 * How large a file this build can actually take, and why that number.
 *
 * The sealing path is in-memory on both sides of the bridge: Kotlin reads the whole
 * file into a `ByteArray`, Rust copies it into a `Vec`, and the AEAD output is a
 * third allocation. So the peak is roughly **twice the file size** above whatever
 * else the process holds.
 *
 * Rust has its own cap (256 MB) but it can never be the one that fires: Android's
 * per-app heap refuses the `ByteArray` long before a 256 MB copy reaches the bridge.
 * A limit that can only be hit after the system has already killed the process is not
 * a limit; it is a crash with better documentation. The rejection therefore happens
 * here, before anything is allocated, and says the file is too big rather than
 * failing later in a place that looks like a bug in the drive.
 *
 * This is **no longer the app's limit.** `SealedSource` seals streamed files one chunk
 * at a time, so anything with a declared size goes through that path and no size cap
 * applies. What remains here is the fallback: a provider that will not report a size
 * leaves no choice but to read the stream, and reading is where the doubling bites.
 *
 * Kept rather than deleted because the fallback is real — `OpenableColumns.SIZE` is
 * advisory — and a fallback without a limit is the crash this file was written to
 * prevent.
 */
internal object FileSizeLimit {

    /**
     * Bytes the **in-memory fallback** will attempt in one file.
     *
     * 64 MiB, chosen so the peak stays under ~130 MB: inside the large-heap ceiling of
     * a modest Android 8+ device with the UI, the Compose runtime, and a session open.
     * Deliberately well below what a phone *can* do — the failure mode of a number
     * that is too generous is a crash on the user's real phone, which CI will never see.
     *
     * Files with a known size do not consult this at all.
     */
    const val MAX_ONE_SHOT_BYTES: Long = 64L * 1024 * 1024

    /** True when this file can be sealed in one pass without risking the process. */
    fun accepts(bytes: Long): Boolean = bytes in 1..MAX_ONE_SHOT_BYTES

    /**
     * The sentence a refused file gets.
     *
     * It names the limit and the reason, because "upload failed" is not actionable
     * and the user's next question will be "how big can it be".
     */
    fun refusal(bytes: Long): String =
        "This file is ${humanBytes(bytes)} and its provider does not report a size, so " +
            "it has to be read into memory. That path stops at " +
            "${humanBytes(MAX_ONE_SHOT_BYTES)}; files with a known size have no such limit."
}
