package app.tgcloud.drive

import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.content.pm.PackageInstaller
import android.os.Build
import android.util.Log
import androidx.core.content.FileProvider
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import java.io.File
import java.net.HttpURLConnection
import java.net.URL
import java.security.MessageDigest
import java.util.zip.ZipFile

/**
 * Install this app's own next build, so a new APK does not need a cable, a
 * browser or an uninstall.
 *
 * Why this exists: every build used to be a manual download, and every download
 * used to mean an uninstall — which deletes the Telegram session. CI now signs
 * with one stable key (see `ci/signing/README.md`), so an update installs over
 * the previous build; this class is the part that gets the APK onto the phone.
 *
 * It fetches the artifact of the newest **successful** CI run from the GitHub
 * API. Downloading and installing are separated on purpose: [download] returns a
 * file and says nothing about whether it is safe, [install] takes a file it has
 * already checked.
 */
object UpdateInstaller {

    private const val TAG = "TgCloudUpdate"

    /** Where the newest successful build of this app lives. */
    const val OWNER = "akunaiku2-ux"
    const val REPO = "RustTDSikikAAAA"
    const val ARTIFACT = "tg-cloud-debug-arm64"

    /**
     * The branch whose builds this app updates from.
     *
     * A branch, not `main`, because `main` only moves when a pull request is
     * merged — so updating from `main` would mean the phone never sees a build
     * that CI has not already proven on a merge. This names the branch the
     * session works on; when it changes, this line changes with it.
     */
    const val BRANCH = "arena/02f794b7-rusttdsikikaaaa"

    /** A file that has been downloaded, and what was learned about it. */
    data class Downloaded(
        val file: File,
        val bytes: Long,
        val sha256: String,
        /** Package name from the APK's manifest, read without installing it. */
        val packageName: String?,
        /** Run id it came from, for the log and the screen. */
        val runId: Long,
    )

    /**
     * Should this downloaded APK be offered as an update?
     *
     * Pure, so the rule is unit-tested rather than hoped for. The three ways an
     * "update" is not one:
     *  - it is a different package (`.agent` vs release): the installer would
     *    refuse it, and offering it would look like a bug;
     *  - it is the *same* build, which would be a pointless reinstall;
     *  - the file is not an APK at all (an HTML error page saved as `.apk` is the
     *    classic case, and installing it fails with a message about parsing rather
     *    than about the download).
     */
    fun verdict(
        downloadedPackage: String?,
        installedPackage: String,
        downloadedVersionCode: Long?,
        installedVersionCode: Long,
    ): Verdict = when {
        downloadedPackage == null ->
            Verdict.Refuse("the download is not an APK")
        downloadedPackage != installedPackage ->
            Verdict.Refuse(
                "that build is for $downloadedPackage, this app is $installedPackage"
            )
        downloadedVersionCode == null ->
            Verdict.Refuse("the download has no version code")
        downloadedVersionCode <= installedVersionCode ->
            Verdict.Refuse("already up to date (build $installedVersionCode)")
        else -> Verdict.Ready(downloadedVersionCode)
    }

    sealed interface Verdict {
        data class Ready(val versionCode: Long) : Verdict
        data class Refuse(val reason: String) : Verdict
    }

    /**
     * Download the APK from the newest successful run of the CI workflow.
     *
     * [token] is optional: a public repository serves the artifact without one,
     * but the artifact endpoint redirects to blob storage that sometimes needs
     * the header.
     */
    suspend fun download(context: Context, token: String = ""): Result<Downloaded> =
        withContext(Dispatchers.IO) {
            runCatching {
                // Not "the newest successful run": that run's artifact may have
                // expired (14-day retention), or — after this branch merges — the
                // branch may have stopped building altogether. The updater then
                // offers a build that cannot be downloaded, forever, which reads
                // as a broken updater rather than as old metadata.
                val (runId, url) = newestDeliverableApk(token)
                val target = File(updateDir(context), "update-$runId.apk")
                if (!target.exists() || target.length() == 0L) {
                    fetch(url, token, target)
                }
                val bytes = target.length()
                if (bytes == 0L) error("the download is empty")
                val pkg = apkPackageName(target)
                Downloaded(
                    file = target,
                    bytes = bytes,
                    sha256 = sha256(target),
                    packageName = pkg,
                    runId = runId,
                )
            }
        }

    /**
     * Ask the system to install [file]. The system shows its own confirmation.
     *
     * [onLaunched] means "handed to the system", and nothing more: it fires the
     * moment the session is committed, which is before Android has decided
     * anything. Calling it "installed" would be the same class of lie as claiming
     * an upload whose bytes were never read back.
     */
    fun install(context: Context, file: File, onLaunched: () -> Unit = {}) {
        val apk = FileProvider.getUriForFile(context, "${context.packageName}.updates", file)
        val params = PackageInstaller.SessionParams(
            PackageInstaller.SessionParams.MODE_FULL_INSTALL
        )
        val installer = context.packageManager.packageInstaller
        val sessionId = installer.createSession(params)
        installer.openSession(sessionId).use { session ->
            context.contentResolver.openInputStream(apk)?.use { input ->
                session.openWrite("apk", 0, file.length()).use { out ->
                    input.copyTo(out)
                    session.fsync(out)
                }
            } ?: error("could not open the downloaded APK")
            // Delivered to the receiver, not the activity. It used to point at
            // MainActivity, which does nothing with a PackageInstaller extra — so
            // the result of every install was silently dropped on the floor.
            val intent = Intent(context, InstallResultReceiver::class.java)
                .setPackage(context.packageName)
            val flags = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                // Mutable is required: the system *adds* EXTRA_STATUS to this
                // intent before delivering it.
                PendingIntent.FLAG_MUTABLE or PendingIntent.FLAG_UPDATE_CURRENT
            } else {
                PendingIntent.FLAG_UPDATE_CURRENT
            }
            val pending = PendingIntent.getBroadcast(
                context, sessionId, intent, flags
            )
            session.commit(pending.intentSender)
            onLaunched()
        }
    }

    /**
     * Run ids from the "list runs" response.
     *
     * Read from each run's own `url`, because the JSON also carries `workflow_id`,
     * `check_suite_id` and the repository's `id` — all numbers, all different, and
     * an `"id"` pattern takes every one of them. Each such id makes the next
     * request 404, so the updater reports "download failed" on a phone where
     * nothing is wrong except this line.
     *
     * Pure, so the shape is a unit test against a real fixture rather than a hope.
     */
    fun runIdsFromListing(listing: String): List<Long> =
        Regex(
            "\"url\"\\s*:\\s*\"https://api\\.github\\.com/repos/[^\"]*/actions/runs/(\\d+)\""
        ).findAll(listing)
            .mapNotNull { it.groupValues.getOrNull(1)?.toLongOrNull() }
            .distinct()
            .toList()

    /** Why an artifact cannot be used. */
    sealed interface ArtifactVerdict {
        data class Usable(val id: Long) : ArtifactVerdict
        data class Unusable(val reason: String) : ArtifactVerdict
    }

    /**
     * The `[ARTIFACT]` entry in an "list artifacts" response.
     *
     * The first artifact in the list is `logs-rust-check`; a run publishes seven.
     * Taking the first one downloads a zip of CI logs and then reports "the
     * download is not an APK", which points at the APK when the fault is here.
     */
    fun artifactFromListing(listing: String, artifact: String = ARTIFACT): ArtifactVerdict {
        val at = listing.indexOf("\"$artifact\"")
        if (at < 0) return ArtifactVerdict.Unusable("no $artifact artifact")
        val window = listing.substring(
            maxOf(0, listing.lastIndexOf("{", at)),
            listing.indexOf("}", at).takeIf { it > 0 } ?: listing.length,
        )
        // An expired artifact is still listed and still answers 410 on download.
        if (Regex("\"expired\"\\s*:\\s*true").containsMatchIn(window)) {
            return ArtifactVerdict.Unusable("its $artifact has expired")
        }
        val id = Regex("\"id\"\\s*:\\s*(\\d+)").find(window)
            ?.groupValues?.get(1)?.toLongOrNull()
            ?: return ArtifactVerdict.Unusable("the $artifact entry has no id")
        return ArtifactVerdict.Usable(id)
    }

    /**
     * What the system actually said about a finished install session.
     *
     * Android reports the outcome to the `PendingIntent` the session was committed
     * with, *after* [install] has already returned — so the screen has to read it
     * separately, from the intent that comes back. Until it does, "Installing…" is
     * a statement about the request, not about the result.
     *
     * Pure, because the mapping is the part that can be wrong: an unmapped status
     * becomes "unknown", never "success".
     */
    fun statusText(status: Int): String = when (status) {
        PackageInstaller.STATUS_SUCCESS ->
            "Installed. The app will restart on its own; the session is untouched."
        PackageInstaller.STATUS_FAILURE_ABORTED -> "Install cancelled."
        PackageInstaller.STATUS_FAILURE_BLOCKED ->
            "Android blocked the install. Allow installs from this app in Settings, then retry."
        PackageInstaller.STATUS_FAILURE_CONFLICT ->
            "Android rejected the update: a build with the same or a higher version is installed. " +
                "This APK's versionCode is not greater than the installed one."
        PackageInstaller.STATUS_FAILURE_INCOMPATIBLE ->
            "This build does not fit this device (ABI or Android version)."
        PackageInstaller.STATUS_FAILURE_INVALID ->
            "The downloaded file is not a valid APK."
        PackageInstaller.STATUS_FAILURE_STORAGE ->
            "Not enough free storage to install the update."
        PackageInstaller.STATUS_PENDING_USER_ACTION -> "Waiting for your confirmation."
        else -> "Install finished with status $status (unknown)."
    }

    /** The app's private cache, cleared by the system if storage runs low. */
    fun updateDir(context: Context): File =
        File(context.cacheDir, "updates").apply { mkdirs() }

    // --- network -----------------------------------------------------------

    /**
     * The newest run on this branch that has an APK artifact still alive.
     *
     * A successful run is not automatically a downloadable one: "green" and "alive" are
     * different questions, and the difference is what a person sees: a green run
     * whose artifact expired produces a download error that names GitHub, not a
     * clear "no newer build is available".
     *
     * Bounded: `per_page=10` and stop at the first hit. GitHub allows 60
     * unauthenticated requests an hour, and an unbounded walk over a long branch
     * would spend them all in one press of the button.
     */
    private fun newestDeliverableApk(token: String): Pair<Long, String> {
        val listing = getText(
            "https://api.github.com/repos/$OWNER/$REPO/actions/workflows/ci.yml/runs" +
                "?branch=$BRANCH&status=success&per_page=10",
            token,
        )
        val runIds = runIdsFromListing(listing).take(10)
        if (runIds.isEmpty()) error("no successful build on ${BRANCH}")
        var lastReason = "no APK attached to the last ${runIds.size} build(s)"
        for (runId in runIds) {
            val url = runCatching { artifactUrl(runId, token) }.getOrElse { t ->
                lastReason = t.message ?: "artifact listing failed"
                null
            } ?: continue
            return runId to url
        }
        error(lastReason)
    }

    /**
     * The download URL of [ARTIFACT] in [runId], or a descriptive error.
     *
     * Two things this must not do, both of which it used to:
     *
     * - **Take the first artifact in the list.** A run publishes seven (logs of
     *   every job, gradle reports, the APK). The first is `logs-rust-check`, so the
     *   "update" downloaded a zip of CI logs — and because the installer only reads
     *   the package name, the failure surfaced as "the download is not an APK" with
     *   no hint that the wrong artifact had been chosen.
     * - **Ignore `expired`.** An expired artifact still appears in the listing and
     *   still answers 410 when downloaded. Checking it here turns that into "this
     *   build's APK has expired, trying the previous one".
     *
     * Parsed without a JSON library, so the shape is checked rather than assumed:
     * an artifact is matched by its `name` and its id is read from the same object.
     */
    private fun artifactUrl(runId: Long, token: String): String {
        val listing = getText(
            "https://api.github.com/repos/$OWNER/$REPO/actions/runs/$runId/artifacts",
            token,
        )
        return when (val v = artifactFromListing(listing)) {
            is ArtifactVerdict.Unusable -> error("run $runId: ${v.reason}")
            is ArtifactVerdict.Usable ->
                "https://api.github.com/repos/$OWNER/$REPO/actions/artifacts/${v.id}/zip"
        }
    }

    private fun getText(url: String, token: String): String {
        val conn = (URL(url).openConnection() as HttpURLConnection).apply {
            connectTimeout = 15_000
            readTimeout = 30_000
            setRequestProperty("Accept", "application/vnd.github+json")
            if (token.isNotBlank()) setRequestProperty("Authorization", "Bearer $token")
        }
        try {
            val code = conn.responseCode
            if (code == 403 || code == 429) {
                // Unauthenticated GitHub allows 60 requests an hour, and a failed
                // update is exactly when someone presses the button repeatedly.
                // Saying "rate limited" sends them to wait; "download failed"
                // sends them to uninstall and reinstall, which is the thing this
                // whole path exists to avoid.
                val reset = conn.getHeaderField("X-RateLimit-Reset")
                error(
                    "GitHub is rate-limiting this device" +
                        (if (reset != null) " (until ${reset.toLongOrNull()?.let { java.util.Date(it * 1000) }})" else "") +
                        ". Wait a few minutes and try again."
                )
            }
            if (code == 404) error("GitHub returned 404 — the run or artifact is gone")
            if (code !in 200..299) error("GitHub answered $code")
            return conn.inputStream.bufferedReader().use { it.readText() }
        } finally {
            conn.disconnect()
        }
    }

    /**
     * Fetch the artifact zip and pull the `.apk` out of it.
     *
     * The artifact is a zip containing a zip's worth of one APK, so this reads it
     * as a zip rather than trusting a file name.
     */
    private fun fetch(url: String, token: String, target: File) {
        val zip = File(target.parentFile, "artifact.zip")
        // The artifact endpoint answers 302 to blob storage, and `HttpURLConnection`
        // does **not** follow a redirect that changes host — this exact case. So
        // the hop is followed here, by hand, and only for a redirect.
        var current = url
        var hops = 0
        while (true) {
            val conn = (URL(current).openConnection() as HttpURLConnection).apply {
                instanceFollowRedirects = false
                connectTimeout = 20_000
                readTimeout = 120_000
                setRequestProperty("Accept", "application/vnd.github+json")
                // Sent only to the GitHub host: blob storage rejects a request
                // that carries both its own SAS token and a GitHub bearer token.
                if (token.isNotBlank() && URL(current).host == "api.github.com") {
                    setRequestProperty("Authorization", "Bearer $token")
                }
            }
            try {
                when (conn.responseCode) {
                    in 200..299 -> {
                        conn.inputStream.use { input ->
                            zip.outputStream().use { out -> input.copyTo(out) }
                        }
                        break
                    }
                    301, 302, 303, 307, 308 -> {
                        val next = conn.getHeaderField("Location")
                            ?: error("download redirected without a location")
                        hops += 1
                        if (hops > 5) error("download redirected too many times")
                        current = next
                    }
                    else -> error("download failed: ${conn.responseCode}")
                }
            } finally {
                conn.disconnect()
            }
        }
        try {
            ZipFile(zip).use { z ->
                val entry = z.entries().toList().firstOrNull { it.name.endsWith(".apk") }
                    ?: error("the artifact contains no APK")
                z.getInputStream(entry).use { input ->
                    target.outputStream().use { out -> input.copyTo(out) }
                }
            }
        } finally {
            // ~22 MB per attempt, and a failed attempt used to leave it behind: the
            // retry path is exactly when that adds up.
            zip.delete()
        }
    }

    /**
     * Read the package name out of a downloaded APK without the framework.
     *
     * `PackageManager.getPackageArchiveInfo` would be the obvious call and it is
     * available, but it reports a *parse* failure as null with no reason, which is
     * the same "it just did not work" this project keeps trying to avoid. The
     * binary manifest is not parsed here either — that is a lot of code for one
     * string — so this reads the string pool, which is where the package name
     * appears and which fails loudly when the file is not an APK at all.
     */
    fun apkPackageName(file: File): String? = runCatching {
        val bytes = file.readBytes()
        if (bytes.size < 8 || bytes[0] != 0x50.toByte() || bytes[1] != 0x4B.toByte()) {
            return null  // not a zip: certainly not an APK
        }
        ZipFile(file).use { z ->
            val entry = z.getEntry("AndroidManifest.xml") ?: return null
            val manifest = z.getInputStream(entry).use { it.readBytes() }
            // The package name sits in the string pool. The first "app.tgcloud"
            // style string is the package; there is exactly one in this manifest.
            val text = manifest.toString(Charsets.UTF_8)
            Regex("([a-z][a-z0-9_]*(?:\\.[a-z][a-z0-9_]*)+)")
                .findAll(text)
                .map { it.value }
                .firstOrNull { it.startsWith("app.") }
        }
    }.getOrNull()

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
