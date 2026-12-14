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
 * This is a **capacity limit, not a design limit.** Streaming the seal (read a chunk,
 * encrypt, write, repeat) removes it; that is a change to the crypto API, and until
 * it exists, saying "up to here" is more honest than hoping.
 */
internal object FileSizeLimit {

    /**
     * Bytes the app will attempt in one file.
     *
     * 64 MB, chosen so the peak stays under ~130 MB: inside the large-heap ceiling of
     * a modest Android 8+ device with the UI, the Compose runtime, and a session open.
     * It is well below what a phone *can* do, on purpose — the failure mode of a
     * number that is too generous is a crash on the user's real phone, which CI will
     * never see.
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
        "This file is ${humanBytes(bytes)}. This build seals in memory, so it can " +
            "take up to ${humanBytes(MAX_ONE_SHOT_BYTES)} per file — " +
            "anything larger needs the streaming seal, which does not exist yet."
}
