package app.tgcloud.drive

import android.util.Log
import app.tgcloud.drive.bridge.CoreBridge
import app.tgcloud.drive.bridge.KeystoreKeys
import app.tgcloud.drive.bridge.ffi.KeyInput
import app.tgcloud.drive.bridge.ffi.SealOptions
import app.tgcloud.drive.bridge.ffi.UploadRequest
import app.tgcloud.drive.bridge.ffi.UploadTarget
import java.io.File
import java.security.MessageDigest

/**
 * One complete, verifiable upload: seal a file, send it, fetch it back, compare.
 *
 * This is the only place in the app that can honestly answer "did the upload
 * work?". A successful `uploadFile` call means Telegram accepted the request; it
 * says nothing about the bytes. So the result carries **measurements** — two
 * digests, two byte counts, a message id — and `ok` is true only when the digests
 * are equal.
 */
object UploadRoundTrip {

    private const val TAG = "TgCloudUpload"

    /** What to report back to the screen. Every field is a number or a fact. */
    data class Report(
        val ok: Boolean,
        val bytesUploaded: Long,
        val bytesDownloaded: Long,
        val localSha256: String,
        val remoteSha256: String,
        val messageId: Long,
        val detail: String,
    ) {
        /** One line for the status text, digest-prefixed so a mismatch is obvious. */
        fun line(): String {
            val local = localSha256.take(12).ifEmpty { "—" }
            val remote = remoteSha256.take(12).ifEmpty { "—" }
            return if (ok) {
                "Upload verified: ${bytesUploaded} B sent, ${bytesDownloaded} B back, " +
                    "sha256 $local on both sides, message $messageId"
            } else {
                "Upload NOT verified: $detail (local $local, remote $remote" +
                    if (messageId != 0L) ", message $messageId)" else ")"
            }
        }
    }

    /**
     * Run the cycle with a generated file of [sizeBytes] bytes.
     *
     * A generated file rather than a real one: the test needs bytes whose hash is
     * known before anything is sent, and a file the user picked could change
     * under the comparison.
     */
    suspend fun run(
        sizeBytes: Int = 200 * 1024,
        partBytes: Long = 512L * 1024L,
    ): Report {
        val sealKey = KeystoreKeys.keyOrNull()
            ?: return failed("Keystore key unavailable — upload test skipped")
        val dir = CoreBridge.cacheDirOrNull()
            ?: return failed("No cache dir — core not initialised")
        val target = CoreBridge.uploadTarget
            ?: return failed("No channel chosen — pick one first")

        val name = "tgcloud-roundtrip.bin"
        val sealedPath = "$dir/roundtrip.tgce"

        // Deterministic bytes: the same content on every run, so a failing
        // digest can be compared with a previous run instead of "it differed".
        val plain = ByteArray(sizeBytes) { ((it * 31 + 7) % 251).toByte() }
        val keys = listOf(KeyInput.Vault(sealKey))

        return try {
            app.tgcloud.drive.bridge.ffi.`encryptBytes`(
                plain,
                sealedPath,
                keys,
                SealOptions(name = name, mime = null, chunkSize = (64 * 1024).toUInt()),
            )
            val sealedBytes = File(sealedPath).length()
            val sealedSha = sha256OfFile(sealedPath)
                ?: return failed("could not digest the sealed file")

            val handle = CoreBridge.sessionHandle()
                ?: return failed("No open session — sign in first")

            Log.i(TAG, "round trip: $sizeBytes B plaintext, $sealedBytes B sealed, target $target")

            val result = handle.verifyUploadRoundTrip(
                UploadRequest(
                    sealedPath = sealedPath,
                    name = name,
                    target = target,
                    partBytes = partBytes.toULong(),
                    maxParts = 64u,
                    manifestJson = "",
                    expectedSha256 = sealedSha,
                ),
                sealedSha,
            )

            Report(
                ok = result.ok,
                bytesUploaded = result.bytesUploaded.toLong(),
                bytesDownloaded = result.bytesDownloaded.toLong(),
                localSha256 = result.localSha256,
                remoteSha256 = result.remoteSha256,
                messageId = result.messageId,
                detail = result.detail,
            )
        } catch (t: Throwable) {
            Log.w(TAG, "round trip failed", t)
            // A sentence, not a stack trace, and never a raw RPC identifier.
            failed(describeUploadFailure(t.message))
        } finally {
            runCatching { File(sealedPath).delete() }
        }
    }

    private fun failed(detail: String) = Report(
        ok = false,
        bytesUploaded = 0,
        bytesDownloaded = 0,
        localSha256 = "",
        remoteSha256 = "",
        messageId = 0,
        detail = detail,
    )

    private fun sha256OfFile(path: String): String? = runCatching {
        val digest = MessageDigest.getInstance("SHA-256")
        File(path).inputStream().use { input ->
            val buffer = ByteArray(64 * 1024)
            while (true) {
                val read = input.read(buffer)
                if (read <= 0) break
                digest.update(buffer, 0, read)
            }
        }
        digest.digest().joinToString("") { "%02x".format(it) }
    }.getOrNull()
}

/**
 * One sentence for a failed upload. Pure, so it is unit-tested on the JVM.
 *
 * Telegram's identifiers are never shown: "CHAT_WRITE_FORBIDDEN" is not advice,
 * and "FILE_PART_INVALID" tells a person nothing they can act on.
 */
internal fun describeUploadFailure(raw: String?): String {
    val msg = raw.orEmpty()
    return when {
        msg.isBlank() -> "Upload failed without a reason. Try again."
        msg.contains("FLOOD", true) -> "Telegram is rate-limiting. Wait a minute, then retry."
        msg.contains("AUTH", true) -> "The session is no longer authorized. Sign in again."
        msg.contains("CHAT_WRITE_FORBIDDEN", true) || msg.contains("CHANNEL_PRIVATE", true) ->
            "You cannot post to that channel. Pick another one."
        msg.contains("too big", true) || msg.contains("FILE_TOO_BIG", true) ->
            "Telegram refused the file size."
        msg.contains("timeout", true) || msg.contains("network", true) ->
            "The network dropped mid-upload. Try again."
        else -> "Upload failed. Try again in a moment."
    }
}
