package app.tgcloud.drive

import android.content.Context
import android.util.Log
import app.tgcloud.drive.bridge.CoreBridge
import app.tgcloud.drive.bridge.KeystoreKeys
import app.tgcloud.drive.bridge.ffi.KeyInput
import app.tgcloud.drive.bridge.ffi.MultipartRequest
import app.tgcloud.drive.bridge.ffi.SealOptions
import app.tgcloud.drive.bridge.ffi.SessionHandle
import app.tgcloud.drive.bridge.ffi.UploadRequest
import app.tgcloud.drive.bridge.ffi.UploadTarget
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import java.io.File
import java.security.MessageDigest

/**
 * Put a file into the drive and prove it can come back out.
 *
 * The steps, and why each exists:
 *
 * 1. **Seal** the plaintext into the drive's own container (TGCE). What reaches
 *    Telegram is ciphertext; the file key never leaves the device.
 * 2. **Plan** the upload: the file is cut into parts, each hashed.
 * 3. **Persist the manifest before the first part.** The manifest is the only index
 *    saying which message holds which bytes. Losing it after the first part lands
 *    turns a file into forty unlabelled messages.
 * 4. **Upload in batches**, saving after each one, so a kill in the middle costs one
 *    batch rather than the whole file, and a restart resumes.
 * 5. **Reassemble and compare.** Download every part back, place each at its recorded
 *    offset, and compare the whole-file digest. This turns "the upload returned Ok"
 *    into "the bytes are there".
 *
 * Two entry points differ only in how the sealed file came to exist: [run] seals a
 * `ByteArray` in memory, [uploadSealed] takes a file already sealed on disk by
 * [SealedSource]. Everything from step 2 onward is one implementation, because a
 * second copy would drift on exactly the details that matter.
 */
object FileUploadFlow {

    private const val TAG = "TgCloudFile"
    private const val SEAL_CHUNK = 64 * 1024
    private const val PART_BYTES = 512 * 1024L
    /** Parts per `uploadFile` call: small enough that a kill costs little. */
    private const val PARTS_PER_BATCH = 4u

    /** Everything the screen shows, as measurements rather than verdicts. */
    data class Report(
        val ok: Boolean,
        val name: String,
        val plaintextBytes: Long,
        val sealedBytes: Long,
        val parts: Int,
        val uploadedParts: Int,
        val bytesDownloaded: Long,
        val expectedSha256: String,
        val actualSha256: String,
        val detail: String,
        /** True when a record survives on disk so the next attempt can resume. */
        val pendingManifest: Boolean,
    ) {
        fun lines(): List<String> = buildList {
            add(
                if (ok) {
                    "Verified: $name — $plaintextBytes B in, $plaintextBytes B out, " +
                        "$uploadedParts/$parts part(s), sha256 ${expectedSha256.take(12)} on both sides"
                } else {
                    "Not verified: $detail"
                }
            )
            if (!ok && uploadedParts > 0) {
                add(
                    "Uploaded $uploadedParts/$parts part(s) are recorded; " +
                        "the next attempt resumes instead of starting over."
                )
            }
            if (!ok && pendingManifest) {
                add("The manifest is saved on this device — the index to those parts is not lost.")
            }
            if (expectedSha256.isNotEmpty()) {
                add("sealed sha256 ${expectedSha256.take(16)}… · $sealedBytes B on disk")
            }
        }
    }

    /**
     * Seal [plaintext] in memory, upload it, and verify it end to end.
     *
     * For files small enough that holding them twice is safe. A file a person
     * actually stores goes through [uploadSealed], which never holds it at all.
     */
    suspend fun run(
        context: Context,
        name: String,
        plaintext: ByteArray,
        onProgress: (String) -> Unit = {},
    ): Report = withContext(Dispatchers.IO) {
        runOnIo(context, name, plaintext, onProgress)
    }

    /**
     * The body of [run], on a worker thread.
     *
     * Split out so the blocking bridge calls cannot be issued from the UI thread by a
     * future caller that forgot the `withContext`: the public entry point always
     * dispatches.
     */
    private suspend fun runOnIo(
        context: Context,
        name: String,
        plaintext: ByteArray,
        onProgress: (String) -> Unit,
    ): Report {
        val sealKey = KeystoreKeys.keyOrNull()
            ?: return fail(name, "Keystore key unavailable — cannot seal, so nothing was uploaded")
        val cache = CoreBridge.cacheDirOrNull()
            ?: return fail(name, "No cache dir — the core is not initialised")
        val target = CoreBridge.uploadTarget
            ?: return fail(name, "No channel chosen — pick one first")
        val handle = CoreBridge.sessionHandle()
            ?: return fail(name, "No open session — sign in first")

        val safeName = name.replace(Regex("[^A-Za-z0-9._-]"), "_").take(80)
        val sealedPath = "$cache/upload-$safeName.tgce"

        return try {
            onProgress("Sealing $safeName…")
            app.tgcloud.drive.bridge.ffi.`encryptBytes`(
                plaintext,
                sealedPath,
                listOf(KeyInput.Vault(sealKey)),
                SealOptions(name = safeName, mime = null, chunkSize = SEAL_CHUNK.toUInt()),
            )
            val sealed = File(sealedPath)
            if (!sealed.exists() || sealed.length() == 0L) {
                return fail(name, "Sealing produced no file")
            }
            uploadPlanned(
                context = context,
                handle = handle,
                sealedPath = sealedPath,
                safeName = safeName,
                sealedBytes = sealed.length(),
                sealedSha = sha256(sealed),
                plaintextBytes = plaintext.size.toLong(),
                target = target,
                onProgress = onProgress,
            )
        } catch (t: Throwable) {
            Log.w(TAG, "upload failed", t)
            fail(name, describeFlowFailure(t))
        } finally {
            runCatching { File(sealedPath).delete() }
        }
    }

    /**
     * Upload a file that is **already sealed on disk**.
     *
     * The path for files large enough that sealing in memory would kill the process.
     * Sealing happened one chunk at a time in [SealedSource]; from here the work is
     * identical to [run].
     */
    suspend fun uploadSealed(
        context: Context,
        sealed: SealedSource.Sealed,
        onProgress: (String) -> Unit = {},
    ): Report = withContext(Dispatchers.IO) {
        val target = CoreBridge.uploadTarget
            ?: return@withContext fail(sealed.name, "No channel chosen — pick one first")
        val handle = CoreBridge.sessionHandle()
            ?: return@withContext fail(sealed.name, "No open session — sign in first")
        try {
            uploadPlanned(
                context = context,
                handle = handle,
                sealedPath = sealed.path,
                safeName = sealed.name,
                sealedBytes = sealed.sealedBytes,
                sealedSha = sealed.sealedSha256,
                plaintextBytes = sealed.plaintextBytes,
                target = target,
                onProgress = onProgress,
            )
        } finally {
            // The sealed copy is transient once its parts are on Telegram: a download
            // reassembles from the channel, not from here.
            runCatching { File(sealed.path).delete() }
        }
    }

    /**
     * Steps 2 to 5, shared by both entry points.
     *
     * Not split further: the manifest save points and the round trip are one
     * sequence, and a reader needs to see them in order to judge whether the ordering
     * is right — which is the part that matters.
     */
    @Suppress("LongMethod")
    private suspend fun uploadPlanned(
        context: Context,
        handle: SessionHandle,
        sealedPath: String,
        safeName: String,
        sealedBytes: Long,
        sealedSha: String,
        plaintextBytes: Long,
        target: UploadTarget,
        onProgress: (String) -> Unit,
    ): Report {
        // Resume only against the same file: name + size + digest, not the name alone.
        // "photo.jpg" that was re-taken is a different file, and resuming it against
        // the old manifest would attach new bytes to old part boundaries.
        val stored = DriveLibrary.find(context, safeName)?.takeIf {
            it.totalBytes == sealedBytes &&
                it.wholeSha256.equals(sealedSha, ignoreCase = true) &&
                it.channelId == target.channelId
        }
        var manifestJson = if (stored != null) {
            onProgress("Resuming at ${stored.uploadedParts} of ${stored.totalParts} part(s)…")
            stored.manifestJson
        } else {
            ""
        }

        var progress = handle.uploadFile(
            UploadRequest(
                sealedPath = sealedPath,
                name = safeName,
                target = target,
                partBytes = PART_BYTES.toULong(),
                maxParts = PARTS_PER_BATCH,
                manifestJson = manifestJson,
                expectedSha256 = sealedSha,
            )
        )
        var rounds = 0
        while (true) {
            // One extra bridge call per *batch*, not per part: the manifest is fetched
            // only where it is about to be persisted, which is why it is not a field on
            // every progress tick.
            manifestJson = handle.uploadManifestJson(
                UploadRequest(
                    sealedPath = sealedPath,
                    name = safeName,
                    target = target,
                    partBytes = PART_BYTES.toULong(),
                    maxParts = 0u,
                    manifestJson = manifestJson,
                    expectedSha256 = sealedSha,
                )
            )
            // Saved after every batch. A kill costs one batch, and the next attempt
            // resumes from the ids recorded here instead of re-sending them.
            DriveLibrary.record(
                context,
                UploadRecord(
                    manifestJson = manifestJson,
                    name = safeName,
                    totalBytes = sealedBytes,
                    wholeSha256 = sealedSha,
                    uploadedParts = progress.uploadedParts.toInt(),
                    totalParts = progress.totalParts.toInt(),
                    channelId = target.channelId,
                    accessHash = target.accessHash,
                ),
            )
            onProgress("Uploaded ${progress.uploadedParts} of ${progress.totalParts} part(s)…")
            if (progress.stop != "more_parts") break
            rounds += 1
            // A bound that is not decoration: a manifest that never advances would
            // otherwise loop forever on a coroutine.
            if (rounds > 100_000) {
                return fail(safeName, "the upload stopped making progress")
            }
            CoreBridge.flushSession()
            progress = handle.uploadFile(
                UploadRequest(
                    sealedPath = sealedPath,
                    name = safeName,
                    target = target,
                    partBytes = PART_BYTES.toULong(),
                    maxParts = PARTS_PER_BATCH,
                    manifestJson = manifestJson,
                    expectedSha256 = sealedSha,
                )
            )
        }

        val uploaded = progress.uploadedParts.toInt()
        val parts = progress.totalParts.toInt()
        if (progress.stop != "complete") {
            return Report(
                ok = false,
                name = safeName,
                plaintextBytes = plaintextBytes,
                sealedBytes = sealedBytes,
                parts = parts,
                uploadedParts = uploaded,
                bytesDownloaded = 0,
                expectedSha256 = sealedSha,
                actualSha256 = "",
                detail = "upload stopped: ${progress.message}",
                pendingManifest = true,
            )
        }

        onProgress("Verifying $parts part(s) against the sealed file…")
        val verified = handle.verifyMultipartRoundTrip(
            MultipartRequest(
                manifestJson = manifestJson,
                expectedSha256 = sealedSha,
                target = target,
                outPath = "",
            )
        )
        if (verified.ok) {
            // Proven end to end, so the row is rewritten with every part marked. Not
            // deleted: this is the drive's record of a stored file.
            DriveLibrary.record(
                context,
                UploadRecord(
                    manifestJson = manifestJson,
                    name = safeName,
                    totalBytes = sealedBytes,
                    wholeSha256 = sealedSha,
                    uploadedParts = parts,
                    totalParts = parts,
                    channelId = target.channelId,
                    accessHash = target.accessHash,
                ),
            )
        }
        return Report(
            ok = verified.ok,
            name = safeName,
            plaintextBytes = plaintextBytes,
            sealedBytes = sealedBytes,
            parts = parts,
            uploadedParts = uploaded,
            bytesDownloaded = verified.bytesDownloaded.toLong(),
            expectedSha256 = verified.expectedSha256,
            actualSha256 = verified.actualSha256,
            detail = verified.detail,
            pendingManifest = !verified.ok,
        )
    }

    /**
     * Fetch a stored file back out and prove the bytes are the original ones.
     *
     * [entry] is the library record. Two checks, because one is not enough: every part
     * must open, and the *whole* reassembly must match the digest recorded when the
     * file was sealed. A part can be readable and still be the wrong part; only the
     * whole-file digest catches that.
     */
    suspend fun download(
        context: Context,
        entry: DriveFile,
        plaintextOut: File? = null,
        onProgress: (String) -> Unit = {},
    ): DownloadResult = withContext(Dispatchers.IO) {
        downloadOnIo(context, entry, plaintextOut, onProgress)
    }

    private suspend fun downloadOnIo(
        context: Context,
        entry: DriveFile,
        plaintextOut: File?,
        onProgress: (String) -> Unit,
    ): DownloadResult {
        val sealKey = KeystoreKeys.keyOrNull()
            ?: return DownloadResult(false, "Keystore key unavailable — cannot unseal")
        val handle = CoreBridge.sessionHandle()
            ?: return DownloadResult(false, "No open session — sign in first")
        // The file's own channel, not the current selection: a file uploaded to A must
        // be fetched from A even after the user moves on to B.
        val target = entry.target()

        return try {
            onProgress("Reassembling ${entry.totalParts} part(s)…")
            val cache = CoreBridge.cacheDirOrNull()
                ?: return DownloadResult(false, "No cache dir — the core is not initialised")
            val sealedPath = "$cache/download-${entry.wholeSha256.take(12)}.tgce"
            val verified = handle.verifyMultipartRoundTrip(
                MultipartRequest(
                    manifestJson = entry.manifestJson,
                    expectedSha256 = entry.wholeSha256,
                    target = target,
                    outPath = sealedPath,
                )
            )
            if (!verified.ok) {
                return DownloadResult(
                    false,
                    "${verified.detail} (expected ${verified.expectedSha256.take(12)}…, " +
                        "got ${verified.actualSha256.take(12)}…)",
                )
            }
            onProgress("Unsealing ${entry.name}…")
            val out = plaintextOut ?: File(context.cacheDir, "download-${entry.name}")
            // The sealed digest was verified a moment ago, so the unseal has nothing
            // left to prove; an empty expectation says so.
            val plainBytes = CoreBridge.decryptFileToPath(
                sealedPath = sealedPath,
                outPath = out.absolutePath,
                keys = listOf(KeyInput.Vault(sealKey)),
                expectedSha256 = "",
            ) ?: return DownloadResult(false, "unsealing failed (${CoreBridge.loadError})")
            File(sealedPath).delete()
            DownloadResult(
                true,
                "Verified and unsealed: ${entry.name} — $plainBytes B written to " +
                    "${out.name}, sha256 of the sealed file matched after download",
                output = out,
            )
        } catch (t: Throwable) {
            Log.w(TAG, "download failed", t)
            DownloadResult(false, describeFlowFailure(t))
        }
    }

    data class DownloadResult(
        val ok: Boolean,
        val message: String,
        val output: File? = null,
    )

    private fun fail(name: String, detail: String) = Report(
        ok = false,
        name = name,
        plaintextBytes = 0,
        sealedBytes = 0,
        parts = 0,
        uploadedParts = 0,
        bytesDownloaded = 0,
        expectedSha256 = "",
        actualSha256 = "",
        detail = detail,
        pendingManifest = false,
    )

    private fun sha256(file: File): String {
        val digest = MessageDigest.getInstance("SHA-256")
        file.inputStream().use { input ->
            val buffer = ByteArray(64 * 1024)
            while (true) {
                val read = input.read(buffer)
                if (read <= 0) break
                digest.update(buffer, 0, read)
            }
        }
        return digest.digest().joinToString("") { "%02x".format(it) }
    }
}

/**
 * One sentence for a failed upload flow. Pure, so it is unit-tested.
 *
 * Telegram's identifiers never appear: "FILE_PART_INVALID" is not advice, and it hides
 * whether the fix is to wait, to sign in again, or to pick another channel.
 */
internal fun describeFlowFailure(t: Throwable): String {
    val msg = (t.message ?: "") + " " + t.javaClass.simpleName
    return when {
        msg.contains("FLOOD", true) -> "Telegram is rate-limiting. Wait a minute, then retry."
        msg.contains("AUTH", true) -> "The session is no longer authorized. Sign in again."
        msg.contains("CHAT_WRITE_FORBIDDEN", true) || msg.contains("CHANNEL_PRIVATE", true) ->
            "You cannot post to that channel. Pick another one."
        msg.contains("changed on disk", true) || msg.contains("source_changed", true) ->
            "The sealed file changed while uploading; the next attempt re-seals it."
        msg.contains("timeout", true) || msg.contains("network", true) ->
            "The network dropped mid-upload. The next attempt resumes."
        msg.isBlank() -> "Upload failed without a reason. Try again."
        else -> "Upload failed. Try again in a moment."
    }
}
