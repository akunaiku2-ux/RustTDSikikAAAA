package app.tgcloud.drive

import android.content.Context
import android.net.Uri
import android.util.Log
import app.tgcloud.drive.bridge.KeystoreKeys
import app.tgcloud.drive.bridge.ffi.KeyInput
import app.tgcloud.drive.bridge.ffi.SealOptions
import java.io.File

/**
 * Turn a picked document into a sealed file in the cache, without holding it in memory.
 *
 * ## Why a copy into the cache first
 *
 * The streaming sealer needs a *file path*, and a picked document is a content URI
 * whose stream can only be read once, in order. Sealing reads its input twice (hash,
 * then emit), so the source has to be seekable — which a URI stream is not.
 *
 * So the picked bytes are copied to the app cache, sealed from there, and the copy is
 * deleted. That costs one local write and buys the whole point: memory use stays at
 * one chunk no matter how large the file is.
 *
 * ## What this does not do
 *
 * It does not check the size against [FileSizeLimit] — the caller does, before
 * spending a copy. A file that is refused after being copied has cost the user a
 * minute of their battery for a message that could have been shown immediately.
 */
object SealedSource {

    private const val TAG = "TgCloudSeal"
    private const val COPY_BUFFER = 256 * 1024

    /** A sealed file on disk, plus the facts needed to upload and verify it. */
    data class Sealed(
        val path: String,
        val name: String,
        val sealedBytes: Long,
        val plaintextBytes: Long,
        val records: Long,
        /**
         * SHA-256 of the **sealed** file, which is what the upload manifest and the
         * round trip compare. It is not the plaintext digest: the parts hold
         * ciphertext, so that is what has to match.
         */
        val sealedSha256: String,
    ) {
        fun lines(): List<String> =
            listOf(
                "Sealed ${humanBytes(plaintextBytes)} → ${humanBytes(sealedBytes)} " +
                    "in $records record(s)",
                "sealed sha256 ${sealedSha256.take(16)}…",
            )
    }

    /**
     * Copy [uri] into the cache, seal it, and return the sealed path.
     *
     * The plaintext copy is deleted before this returns, whether or not sealing
     * worked — it is the user's data in an unprotected temporary file, and the only
     * thing that should outlive this call is the sealed version.
     */
    suspend fun seal(context: Context, uri: Uri, displayName: String): Sealed =
        kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.IO) {
            sealOnIo(context, uri, displayName)
        }

    private fun sealOnIo(context: Context, uri: Uri, displayName: String): Sealed {
        val cache = app.tgcloud.drive.bridge.CoreBridge.cacheDirOrNull()
            ?: error("no cache dir — the core is not initialised")
        val sealKey = KeystoreKeys.keyOrNull()
            ?: error("Keystore key unavailable — cannot seal")

        val safeName = displayName.replace(Regex("[^A-Za-z0-9._-]"), "_").take(80)
        val source = File(cache, "plain-$safeName")
        val sealedPath = File(cache, "sealed-$safeName.tgce")

        try {
            copyTo(context, uri, source)
            val plaintextBytes = source.length()
            val sealed = app.tgcloud.drive.bridge.ffi.`encryptFileStreaming`(
                source.absolutePath,
                sealedPath.absolutePath,
                listOf(KeyInput.Vault(sealKey)),
                SealOptions(name = safeName, mime = null, chunkSize = 0u),
            )
            val sha = sha256Of(sealedPath)
            Log.i(
                TAG,
                "sealed $safeName: $plaintextBytes → ${sealedPath.length()} B, " +
                    "${sealed.records} record(s)",
            )
            return Sealed(
                path = sealedPath.absolutePath,
                name = safeName,
                sealedBytes = sealedPath.length(),
                plaintextBytes = plaintextBytes,
                records = sealed.records.toLong(),
                sealedSha256 = sha,
            )
        } finally {
            // The plaintext copy must not outlive the call, including on failure.
            source.delete()
        }
    }

    private fun copyTo(context: Context, uri: Uri, target: File) {
        context.contentResolver.openInputStream(uri)?.use { input ->
            target.outputStream().use { output ->
                val buffer = ByteArray(COPY_BUFFER)
                while (true) {
                    val read = input.read(buffer)
                    if (read <= 0) break
                    output.write(buffer, 0, read)
                }
            }
        } ?: error("the provider would not open the chosen file")
    }

    private fun sha256Of(file: File): String {
        val digest = java.security.MessageDigest.getInstance("SHA-256")
        file.inputStream().use { input ->
            val buffer = ByteArray(COPY_BUFFER)
            while (true) {
                val read = input.read(buffer)
                if (read <= 0) break
                digest.update(buffer, 0, read)
            }
        }
        return digest.digest().joinToString("") { "%02x".format(it) }
    }
}
