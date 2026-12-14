package app.tgcloud.drive

import android.content.ClipData
import android.content.ClipboardManager
import android.net.Uri
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import androidx.lifecycle.lifecycleScope
import app.tgcloud.drive.bridge.CoreBridge
import app.tgcloud.drive.bridge.KeystoreKeys
import app.tgcloud.drive.bridge.ffi.CoreStatus
import app.tgcloud.drive.bridge.ffi.KeyInput
import app.tgcloud.drive.bridge.ffi.SealOptions
import app.tgcloud.drive.bridge.ffi.SealedInfo
import app.tgcloud.drive.bridge.ffi.SessionKeys
import app.tgcloud.drive.bridge.ffi.UploadTarget
import app.tgcloud.drive.ui.ChannelPickerScreen
import app.tgcloud.drive.ui.LoginScreen
import app.tgcloud.drive.ui.TgCloudTheme
import java.io.File
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/**
 * Single activity (see docs/ARCHITECTURE.md §11.2). UI is thin: Compose +
 * Material 3 Expressive. Business logic lives in the Rust core.
 */
class MainActivity : ComponentActivity() {
    /**
     * Flush the sealed session when the app stops.
     *
     * A login that completed is durable only once its row is written; the Rust
     * side flushes on drop, but this makes the ordering explicit and keeps a
     * cold start from re-requesting a code it already used.
     */
    override fun onStop() {
        super.onStop()
        lifecycleScope.launch { CoreBridge.flushSession() }
    }

    /**
     * Delivers an install result to the screen while the activity is alive.
     *
     * [onStop] is where the app went to the background to show the installer. If
     * the install **succeeds** the process is replaced and the next start reads
     * the stored sentence; if it **fails** nothing restarts and this activity
     * comes back exactly as it was — so without this hook the one case a person
     * most needs explained is the one that says nothing.
     *
     * Kept as a plain callback rather than reading prefs in a composable: the
     * store's `consume` has a side effect, and a recomposition must not eat a
     * message.
     */
    override fun onResume() {
        super.onResume()
        installResult?.invoke(
            app.tgcloud.drive.InstallResultReceiver.Store.consume(this) ?: return
        )
    }

    /** Set by the composition; called with a sentence from the install receiver. */
    var installResult: ((String) -> Unit)? = null

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        // Point the core at this app's private database before any UI reads
        // status; the session count comes from there, not from Kotlin state.
        CoreBridge.initialize(applicationContext)
        setContent {
            // The composition's context, for the persisted upload target below.
            val appContext = androidx.compose.ui.platform.LocalContext.current
            TgCloudTheme {
                Scaffold(modifier = Modifier.fillMaxSize()) { innerPadding ->
                    // F5: the login screen is the entry point. Home stays
                    // reachable for core diagnostics and the self-tests; until
                    // the flow is wired to the live client it is one button
                    // away, not a hidden screen.
                    //
                    // `rememberSaveable`, not `remember`: Android destroys this
                    // activity whenever it is backgrounded under memory pressure,
                    // and `remember` came back empty — the picker closed itself
                    // and the app returned to the login screen while the session
                    // was still open (device report R15). Saved state survives
                    // exactly that.
                    var showHome by androidx.compose.runtime.saveable.rememberSaveable {
                        androidx.compose.runtime.mutableStateOf(false)
                    }
                    var showPicker by androidx.compose.runtime.saveable.rememberSaveable {
                        androidx.compose.runtime.mutableStateOf(false)
                    }
                    var chosenTarget by androidx.compose.runtime.saveable.rememberSaveable {
                        androidx.compose.runtime.mutableStateOf<String?>(null)
                    }
                    // The channel itself lives in SharedPreferences, because the
                    // picker's choice has to outlive the process, not just the
                    // activity. See UploadTargetStore for why storing it at all is
                    // safe.
                    LaunchedEffect(Unit) {
                        if (chosenTarget != null) return@LaunchedEffect
                        val account = CoreBridge.uploadTarget
                        if (account != null) return@LaunchedEffect
                        val restored = UploadTargetStore.consume(
                            context = appContext,
                            accountId = CoreBridge.currentAccountId(),
                        )
                        if (restored != null) {
                            CoreBridge.setUploadTarget(restored.target)
                            chosenTarget = restored.title
                        }
                    }
                    when {
                        showHome -> HomeScreen(
                            modifier = Modifier.padding(innerPadding),
                            onBack = { showHome = false },
                        )
                        showPicker -> ChannelPickerScreen(
                            modifier = Modifier.padding(innerPadding),
                            onBack = { showPicker = false },
                            onChosen = { title, id, hash ->
                                // Remembered in memory only; the ids are
                                // session-bound, so they are re-fetched rather
                                // than trusted from disk later.
                                chosenTarget = "$title ($id)"
                                val target = UploadTarget(channelId = id, accessHash = hash)
                                CoreBridge.setUploadTarget(target)
                                // Survives the process, so a backgrounded app does
                                // not lose the channel the user just picked.
                                UploadTargetStore.save(
                                    context = appContext,
                                    target = target,
                                    title = "$title ($id)",
                                    accountId = CoreBridge.currentAccountId(),
                                )
                                showPicker = false
                            },
                        )
                        else -> LoginScreen(
                            modifier = Modifier.padding(innerPadding),
                            onOpenDiagnostics = { showHome = true },
                            onOpenChannelPicker = { showPicker = true },
                        )
                    }
                }
            }
        }
    }
}

/**
 * Home screen: proves end-to-end wiring of Compose → CoreBridge → UniFFI →
 * Rust and reports the real status of the native core.
 *
 * Everything shown here comes back from Rust; Compose only formats it. When
 * the core cannot be reached the screen says so instead of pretending.
 */
@Composable
fun HomeScreen(
    modifier: Modifier = Modifier,
    onBack: () -> Unit = {},
) {
    var status by remember { mutableStateOf<CoreStatus?>(null) }
    var probed by remember { mutableStateOf(false) }
    var vaultText by remember { mutableStateOf("") }
    var vaultBusy by remember { mutableStateOf(false) }
    var cryptoText by remember { mutableStateOf("") }
    var cryptoBusy by remember { mutableStateOf(false) }
    var recoveryText by remember { mutableStateOf("") }
    var recoveryBusy by remember { mutableStateOf(false) }
    var streamText by remember { mutableStateOf("") }
    var streamBusy by remember { mutableStateOf(false) }
        var roundTripBusy by remember { mutableStateOf(false) }
        var roundTripText by remember { mutableStateOf("") }
        var updateBusy by remember { mutableStateOf(false) }
        var updateText by remember { mutableStateOf("") }
        var fileBusy by remember { mutableStateOf(false) }
        var fileLines by remember { mutableStateOf<List<String>>(emptyList()) }
        var library by remember { mutableStateOf<List<DriveFile>>(emptyList()) }
        var libraryNote by remember { mutableStateOf<String?>(null) }
        // Bumped after an upload finishes so the list is re-read from disk; the
        // library is the source of truth, not this composable's memory of it.
        var libraryVersion by remember { mutableStateOf(0) }
        // Name of the file whose delete button has been pressed once. Deleting the
        // parts of an encrypted file cannot be undone — this device holds the only
        // key — so the second press is the confirmation, not a dialog to dismiss.
        var armedDelete by remember { mutableStateOf<String?>(null) }
        // The name being edited, and the draft. Null means no rename is open.
        var renaming by remember { mutableStateOf<String?>(null) }
        var renameDraft by remember { mutableStateOf("") }
        var renameNote by remember { mutableStateOf<String?>(null) }
    var lastCrash by remember { mutableStateOf<String?>(null) }
    var accountIds by remember { mutableStateOf<List<String>>(emptyList()) }
    var accountsBusy by remember { mutableStateOf(false) }
    var accountsNote by remember { mutableStateOf("") }
    var decryptText by remember { mutableStateOf("") }
    var decryptBusy by remember { mutableStateOf(false) }
    val activity = LocalContext.current
    val scope = rememberCoroutineScope()

    // The activity outlives recompositions; hand it a way to push an install
    // result into this state without the activity knowing about Compose.
    //
    // `activity` here is a Context — LocalContext.current is the host, typed as
    // its supertype — so the hook lives on MainActivity and needs the cast. A
    // null cast (a preview, a different host) simply leaves the callback unset,
    // which costs the resume path and keeps the next-start path.
    val host = activity as? MainActivity
    androidx.compose.runtime.DisposableEffect(host) {
        host?.installResult = { sentence: String -> updateText = sentence }
        onDispose { host?.installResult = null }
    }

    LaunchedEffect(Unit) {
        status = CoreBridge.coreStatus()
        probed = true
        lastCrash = CrashLog.readOrNull(activity)
        accountIds = CoreBridge.storedAccountIds()
        // The result of an install that finished while the app was in the
        // background — which is what an in-place update is. Without this the
        // screen could only ever report "Installing…", never what happened.
        InstallResultReceiver.Store.consume(activity)?.let { updateText = it }
    }

    // Read on every start and after every upload: a file uploaded in a previous
    // session, possibly before an in-place update, is exactly the case this is for.
    LaunchedEffect(libraryVersion) {
        library = DriveLibrary.list(activity)
        libraryNote = DriveLibrary.damageNote()
    }

    Column(
        // Scrollable: with five self-test buttons plus a crash report the
        // content is taller than a small phone's screen, and a `Column` that
        // overflows simply hides its last child.
        modifier = modifier
            .fillMaxSize()
            .verticalScroll(rememberScrollState())
            .padding(24.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp),
        horizontalAlignment = Alignment.CenterHorizontally
    ) {
        Text(
            text = stringResource(R.string.app_name),
            style = MaterialTheme.typography.headlineLarge
        )
        Text(
            text = stringResource(R.string.bootstrap_notice),
            style = MaterialTheme.typography.bodyMedium
        )
        Text(
            text = coreStatusLine(status, probed),
            style = MaterialTheme.typography.labelLarge
        )
        // The raw load failure, in full. On a device with a broken native
        // dependency this single line is the whole diagnosis, and asking a user
        // to find it with adb is unreasonable.
        CoreBridge.loadError?.let { why ->
            Text(
                text = why,
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.error,
            )
        }

        // If the app crashed before, this is where the user can read it — no
        // adb, no logcat, and the text can be copied into a report.
        lastCrash?.let { crash ->
            Text(
                text = "Previous crash captured (tap to copy, details below)",
                style = MaterialTheme.typography.labelMedium,
                color = MaterialTheme.colorScheme.error,
            )
            Text(
                text = crash.take(2000),
                style = MaterialTheme.typography.bodySmall,
                modifier = Modifier
                    .fillMaxWidth()
                    .horizontalScroll(rememberScrollState())
            )
            Button(
                onClick = {
                    val clipboard =
                        activity.getSystemService(ClipboardManager::class.java)
                    clipboard?.setPrimaryClip(ClipData.newPlainText("TG Cloud crash", crash))
                },
                modifier = Modifier.fillMaxWidth(),
            ) {
                Text("Copy crash report")
            }
            Button(
                onClick = {
                    CrashLog.clear(activity)
                    lastCrash = null
                },
                modifier = Modifier.fillMaxWidth(),
            ) {
                Text("Clear crash report")
            }
        }

        // D-040 / D-046 cleanup. Ids only — never phone numbers.
        //
        // The wording used to say "a row from the old self-test bug is not a real
        // login". That was true when the only rows this table could hold were
        // debris; since D-044 wired real sign-in it is false, and a user reading
        // it did the reasonable thing and deleted a live session. A row with a
        // real account id IS a session, and the label now says so.
        if (accountIds.isNotEmpty()) {
            Text(
                text = "Stored session rows: ${accountIds.joinToString(", ")}",
                style = MaterialTheme.typography.bodySmall,
            )
            Text(
                text = "These are stored Telegram sessions. Removing one signs that " +
                    "account out and deletes its saved login — you would have to sign " +
                    "in again. Only the local-default row can be debris from the old " +
                    "self-test bug.",
                style = MaterialTheme.typography.labelSmall,
            )
            // Two taps, and the second one names the rows. A single tap that
            // silently deletes a live session is how D-046 happened.
            var confirmRemove by remember { mutableStateOf(false) }
            LaunchedEffect(accountIds) {
                if (accountIds.isEmpty()) confirmRemove = false
            }
            Button(
                enabled = !accountsBusy,
                onClick = {
                    if (!confirmRemove) {
                        confirmRemove = true
                        accountsNote = "Tap again to delete: ${accountIds.joinToString(", ")}" +
                            " — each is a stored login."
                        return@Button
                    }
                    confirmRemove = false
                    accountsBusy = true
                    accountsNote = ""
                    scope.launch {
                        val removed = accountIds.filter { CoreBridge.forgetSession(it) }
                        accountIds = CoreBridge.storedAccountIds()
                        accountsNote = if (removed.isEmpty()) {
                            "Nothing removed."
                        } else {
                            "Removed ${removed.size} row(s) — sign in again to get a session back."
                        }
                        accountsBusy = false
                    }
                },
                modifier = Modifier.fillMaxWidth(),
            ) {
                Text(
                    when {
                        accountsBusy -> "Removing…"
                        confirmRemove -> "Confirm: delete ${accountIds.size} session(s)"
                        else -> "Remove stored session rows"
                    }
                )
            }
        }
        if (accountsNote.isNotEmpty()) {
            Text(text = accountsNote, style = MaterialTheme.typography.bodySmall)
        }

        // F6 device probe: the seal key now comes from the Android Keystore,
        // never from a constant. If the Keystore is unusable the button says so
        // — there is deliberately no fallback key.
        Button(
            enabled = !vaultBusy,
            onClick = {
                vaultBusy = true
                vaultText = ""
                scope.launch {
                    vaultText = guardedStep("runVaultProbe") { runVaultProbe() }
                    vaultBusy = false
                }
            },
            modifier = Modifier.fillMaxWidth(),
        ) {
            Text(if (vaultBusy) "Checking vault…" else "Test encrypted session storage")
        }

        if (vaultText.isNotEmpty()) {
            Text(text = vaultText, style = MaterialTheme.typography.bodySmall)
        }

        // Round-trip a real file through TGCE using the Keystore key: seal a
        // generated buffer, read a range back, compare. This is the smallest
        // end-to-end proof that encryption works on *this* device.
        Button(
            enabled = !cryptoBusy,
            onClick = {
                cryptoBusy = true
                cryptoText = ""
                scope.launch {
                    cryptoText = guardedStep("runCryptoSelfTest") { runCryptoSelfTest() }
                    cryptoBusy = false
                }
            },
            modifier = Modifier.fillMaxWidth(),
        ) {
            Text(if (cryptoBusy) "Encrypting…" else "Test file encryption (TGCE)")
        }

        if (cryptoText.isNotEmpty()) {
            Text(text = cryptoText, style = MaterialTheme.typography.bodySmall)
        }

        // Recovery drill, on device: seal, export a bundle, throw the original
        // key away, recover with the bundle passphrase only.
        Button(
            enabled = !recoveryBusy,
            onClick = {
                recoveryBusy = true
                recoveryText = ""
                scope.launch {
                    recoveryText = guardedStep("runRecoveryDrill") { runRecoveryDrill() }
                    recoveryBusy = false
                }
            },
            modifier = Modifier.fillMaxWidth(),
        ) {
            Text(if (recoveryBusy) "Running drill…" else "Test recovery bundle")
        }

        if (recoveryText.isNotEmpty()) {
            Text(text = recoveryText, style = MaterialTheme.typography.bodySmall)
        }

        // Seekable streaming: seal a file, serve it on 127.0.0.1 with a token,
        // then fetch two different ranges over real HTTP and compare bytes.
        // This is the code path an external player (VLC) will use.
        Button(
            enabled = !streamBusy,
            onClick = {
                streamBusy = true
                streamText = ""
                scope.launch {
                    streamText = guardedStep("runStreamSelfTest") { runStreamSelfTest() }
                    streamBusy = false
                }
            },
            modifier = Modifier.fillMaxWidth(),
        ) {
            Text(if (streamBusy) "Streaming…" else "Test range streaming (HTTP)")
        }

        if (streamText.isNotEmpty()) {
            Text(text = streamText, style = MaterialTheme.typography.bodySmall)
        }

        // The only test that proves an upload: seal a file, POST it to the
        // chosen channel, fetch the document back, and compare SHA-256 digests.
        // "Ok" from the upload alone means Telegram accepted the request; it
        // does not mean the bytes survived. This one checks the bytes.
        Button(
            enabled = !roundTripBusy,
            onClick = {
                roundTripBusy = true
                roundTripText = ""
                scope.launch {
                    // The report carries digests; `line()` is the one-sentence
                    // version of it, which is what this screen shows.
                    roundTripText = guardedStep("runUploadRoundTrip") {
                        withContext(Dispatchers.IO) { UploadRoundTrip.run().line() }
                    }
                    roundTripBusy = false
                }
            },
            modifier = Modifier.fillMaxWidth(),
        ) {
            Text(if (roundTripBusy) "Verifying upload…" else "Test upload + download (live)")
        }

        if (roundTripText.isNotEmpty()) {
            Text(text = roundTripText, style = MaterialTheme.typography.bodySmall)
        }

        // Real files: pick one, seal it, upload it in verified parts, and keep the
        // manifest so it can be fetched back later — including after a restart.
        //
        // Distinct from the test above on purpose. That one proves the transport
        // with bytes nobody wants; this one proves it with a file the user chose,
        // and it leaves something behind that can be downloaded again.
        val pickFile = rememberLauncherForActivityResult(
            ActivityResultContracts.OpenDocument()
        ) { uri: Uri? ->
            if (uri == null) return@rememberLauncherForActivityResult
            fileBusy = true
            fileLines = listOf("Reading the chosen file…")
            scope.launch {
                val report = guardedStep("uploadChosenFile") {
                    val context = activity.applicationContext
                    val declared = withContext(Dispatchers.IO) { querySizeBytes(context, uri) }
                    if (declared == 0L) {
                        return@guardedStep "The chosen file is empty."
                    }
                    val display = withContext(Dispatchers.IO) {
                        queryDisplayName(context, uri) ?: "picked-${declared ?: 0}.bin"
                    }

                    // Two paths, chosen by size, one behaviour.
                    //
                    // Small files go through the in-memory seal, which is simpler and
                    // already device-proven. Anything larger is copied to the cache and
                    // sealed one chunk at a time, so the file never has to fit in the
                    // heap — which is what "no size limit" actually means here.
                    val run = if (declared != null) {
                        fileLines = listOf("Sealing $display (streamed)…")
                        val sealed = SealedSource.seal(context, uri, display)
                        FileUploadFlow.uploadSealed(
                            context = context,
                            sealed = sealed,
                            onProgress = { line -> fileLines = listOf(line) },
                        )
                    } else {
                        // A provider that will not say how large the file is: read it,
                        // and let the size check decide whether that was wise.
                        val bytes = withContext(Dispatchers.IO) {
                            context.contentResolver.openInputStream(uri)?.use { it.readBytes() }
                        } ?: return@guardedStep "Could not read the chosen file."
                        if (bytes.isEmpty()) return@guardedStep "The chosen file is empty."
                        if (!FileSizeLimit.accepts(bytes.size.toLong())) {
                            return@guardedStep FileSizeLimit.refusal(bytes.size.toLong())
                        }
                        FileUploadFlow.run(
                            context = context,
                            name = display,
                            plaintext = bytes,
                            onProgress = { line -> fileLines = listOf(line) },
                        )
                    }
                    run.lines().joinToString("\n")
                }
                fileLines = report.split("\n").filter { it.isNotBlank() }
                fileBusy = false
                libraryVersion += 1
            }
        }

        Button(
            enabled = !fileBusy,
            onClick = { pickFile.launch(arrayOf("*/*")) },
            modifier = Modifier.fillMaxWidth(),
        ) {
            Text(if (fileBusy) "Uploading…" else "Upload a real file & verify")
        }

        fileLines.forEach { line ->
            Text(text = line, style = MaterialTheme.typography.bodySmall)
        }

        // The drive itself: every file this device has uploaded, with its bytes
        // still on Telegram. Each row can be fetched back and checked.
        //
        // A row appears here only because its manifest was written before the first
        // part went up, so there is no state where this list promises a file that
        // cannot be fetched. A half-uploaded file stays in the list on purpose: it
        // is the one that needs resuming.
        if (library.isEmpty() && libraryNote == null) {
            Text(
                text = "No files yet. Anything uploaded here stays in the list, " +
                    "including after a restart or an update.",
                style = MaterialTheme.typography.bodySmall,
            )
        }

        libraryNote?.let { note ->
            // Shown instead of "no files", because a library that cannot be read is
            // not an empty library and saying so would invite a re-upload over it.
            Text(text = note, style = MaterialTheme.typography.bodySmall)
        }

        renameNote?.let { note ->
            Text(text = note, style = MaterialTheme.typography.bodySmall)
        }

        library.forEach { file ->
            Column(modifier = Modifier.fillMaxWidth()) {
                Text(text = file.rowText(), style = MaterialTheme.typography.bodySmall)
                Button(
                    enabled = !fileBusy,
                    onClick = {
                        fileBusy = true
                        fileLines = listOf("Fetching ${file.name}…")
                        scope.launch {
                            val out = File(
                                activity.getExternalFilesDir(null) ?: activity.filesDir,
                                DriveLibrary.downloadName(file),
                            )
                            val result = FileUploadFlow.download(
                                context = activity.applicationContext,
                                entry = file,
                                plaintextOut = out,
                                onProgress = { line -> fileLines = listOf(line) },
                            ).let { r -> if (r.ok) r.message else "Not verified: ${r.message}" }
                            fileLines = listOf(result)
                            fileBusy = false
                        }
                    },
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Text(
                        if (fileBusy) "Working…"
                        else "Download ${file.name} and check the bytes"
                    )
                }
                // Rename, inline. Not a dialog: the keyboard is the only thing that
                // should get focus, and a dialog would cover the row it is editing.
                if (renaming == file.name) {
                    OutlinedTextField(
                        value = renameDraft,
                        onValueChange = { renameDraft = it },
                        label = { Text("New name") },
                        singleLine = true,
                        modifier = Modifier.fillMaxWidth(),
                    )
                    Button(
                        enabled = renameDraft.isNotBlank(),
                        onClick = {
                            val ok = DriveLibrary.rename(
                                activity.applicationContext,
                                from = file.name,
                                to = renameDraft,
                            )
                            renameNote = if (ok) {
                                "Renamed to ${renameDraft.trim()}."
                            } else {
                                "That name is blank or already taken."
                            }
                            renaming = null
                            libraryVersion += 1
                        },
                        modifier = Modifier.fillMaxWidth(),
                    ) {
                        Text("Save name")
                    }
                } else {
                    Button(
                        enabled = !fileBusy,
                        onClick = {
                            renaming = file.name
                            renameDraft = file.name
                            renameNote = null
                        },
                        modifier = Modifier.fillMaxWidth(),
                    ) {
                        Text("Rename ${file.name}")
                    }
                }

                // Two taps, and the first one says what the second will do. A
                // dialog would be the usual choice; a button that changes its own
                // label cannot be dismissed by accident and needs no extra state
                // to lose across a recomposition.
                val armed = armedDelete == file.name
                Button(
                    enabled = !fileBusy,
                    onClick = {
                        if (!armed) {
                            armedDelete = file.name
                        } else {
                            armedDelete = null
                            fileBusy = true
                            fileLines = listOf("Deleting ${file.name}…")
                            scope.launch {
                                val result = DeleteFlow.run(
                                    context = activity.applicationContext,
                                    file = file,
                                    onProgress = { line -> fileLines = listOf(line) },
                                )
                                fileLines = result.lines()
                                fileBusy = false
                                libraryVersion += 1
                            }
                        }
                    },
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Text(
                        if (armed) "Tap again to delete ${file.name} — this cannot be undone"
                        else "Delete ${file.name}"
                    )
                }
            }
        }

        // Self-update: fetch the newest CI build and install it over this one.
        //
        // This exists because the alternative was a manual download and an
        // uninstall per build, and an uninstall deletes the Telegram session.
        // The signing key is now stable, so the system accepts the install.
        Button(
            enabled = !updateBusy,
            onClick = {
                updateBusy = true
                updateText = "Looking for a newer build…"
                scope.launch {
                    updateText = guardedStep("checkForUpdate") {
                        withContext(Dispatchers.IO) { checkAndInstallUpdate(activity) }
                    }
                    updateBusy = false
                }
            },
            modifier = Modifier.fillMaxWidth(),
        ) {
            Text(if (updateBusy) "Checking for updates…" else "Check for update & install")
        }

        if (updateText.isNotEmpty()) {
            Text(text = updateText, style = MaterialTheme.typography.bodySmall)
        }

        // Whole-file decrypt, the counterpart of the TGCE test above. Seal a
        // file larger than one window, decrypt it back to disk, and compare the
        // bytes: this is the download path an external player or the share
        // sheet will use.
        Button(
            enabled = !decryptBusy,
            onClick = {
                decryptBusy = true
                decryptText = ""
                scope.launch {
                    decryptText = guardedStep("runDecryptSelfTest") { runDecryptSelfTest() }
                    decryptBusy = false
                }
            },
            modifier = Modifier.fillMaxWidth(),
        ) {
            Text(if (decryptBusy) "Decrypting…" else "Test whole-file decrypt")
        }

        if (decryptText.isNotEmpty()) {
            Text(text = decryptText, style = MaterialTheme.typography.bodySmall)
        }

        Button(onClick = onBack, modifier = Modifier.fillMaxWidth()) {
            Text("Back to sign-in")
        }
    }
}

/**
 * Run a self-test and turn **any** failure into a line of text.
 *
 * A diagnostics screen exists to *report* breakage; if a self-test can kill the
 * process it fails at its only job. The device crash on this screen was an
 * `UnsatisfiedLinkError` (an `Error`, not an `Exception`) escaping an
 * unguarded call (D-039), so this catches `Throwable` deliberately.
 */
internal suspend fun guardedStep(what: String, block: suspend () -> String): String = try {
    block()
} catch (t: Throwable) {
    "$what failed: ${t.javaClass.name}: ${t.message ?: "(no message)"}"
}

/**
 * Look for a newer build, download it, check it, and hand it to the installer.
 *
 * Every step reports what it found. A refusal is a normal outcome — "already up
 * to date" is the common one — and the sentence says which check said no.
 */
internal suspend fun checkAndInstallUpdate(context: android.content.Context): String =
    withContext(Dispatchers.IO) {
        val installed = context.packageManager.getPackageInfo(context.packageName, 0)
        val installedCode = if (android.os.Build.VERSION.SDK_INT >= 28) {
            installed.longVersionCode
        } else {
            @Suppress("DEPRECATION")
            installed.versionCode.toLong()
        }
        val downloaded = UpdateInstaller.download(context).getOrElse { failure ->
            return@withContext "Could not download an update: " +
                (failure.message ?: failure.javaClass.simpleName)
        }
        val code = readVersionCode(context, downloaded.file)
        when (val verdict = UpdateInstaller.verdict(
            downloadedPackage = downloaded.packageName,
            installedPackage = context.packageName,
            downloadedVersionCode = code,
            installedVersionCode = installedCode,
        )) {
            is UpdateInstaller.Verdict.Refuse -> {
                // The file is useless either way; do not leave it in the cache.
                downloaded.file.delete()
                "No update installed: ${verdict.reason}"
            }
            is UpdateInstaller.Verdict.Ready -> {
                UpdateInstaller.install(context, downloaded.file)
                "Installing build ${verdict.versionCode} " +
                    "(${downloaded.bytes} bytes, sha256 ${downloaded.sha256.take(12)}). " +
                    "Android will ask you to confirm."
            }
        }
    }

/**
 * The version code inside a downloaded APK, for the update decision.
 *
 * `getPackageArchiveInfo` is the only supported way to read it without installing,
 * and on API 33+ it needs the archive path as a flag argument. Returning null is
 * not a failure to report separately: [UpdateInstaller.verdict] turns "no version
 * code" into "the download is not an APK", which is the honest sentence.
 */
private fun readVersionCode(context: android.content.Context, file: java.io.File): Long? =
    runCatching {
        val info = if (android.os.Build.VERSION.SDK_INT >= 33) {
            context.packageManager.getPackageArchiveInfo(
                file.absolutePath,
                android.content.pm.PackageManager.PackageInfoFlags.of(0L),
            )
        } else {
            @Suppress("DEPRECATION")
            context.packageManager.getPackageArchiveInfo(file.absolutePath, 0)
        }
        info?.let { androidx.core.content.pm.PackageInfoCompat.getLongVersionCode(it) }
    }.getOrNull()

/**
 * End-to-end proof that an encrypted file can be *seeked* over HTTP.
 *
 * Seals 300 KB, starts the loopback server, then issues two range requests with
 * a plain `HttpURLConnection` (no media player, so a failure is unambiguous)
 * and compares the returned bytes with the original. Reports how many bytes the
 * server had to read: that number is the whole point of the format.
 */
internal suspend fun runStreamSelfTest(): String = withContext(Dispatchers.IO) {
    val sealKey = KeystoreKeys.keyOrNull()
        ?: return@withContext "Keystore key unavailable — streaming skipped"
    val dir = CoreBridge.cacheDirOrNull()
        ?: return@withContext "No cache dir — core not initialised"
    val plain = ByteArray(300 * 1024) { ((it * 7) % 251).toByte() }
    val sealedPath = "$dir/stream.tgce"
    try {
        app.tgcloud.drive.bridge.ffi.`encryptBytes`(
            plain,
            sealedPath,
            listOf(KeyInput.Vault(sealKey)),
            SealOptions(name = "stream.mp4", mime = null, chunkSize = (64 * 1024).toUInt()),
        )
        val handle = CoreBridge.openStream(
            sealedPath = sealedPath,
            displayName = "stream.mp4",
            keys = listOf(KeyInput.Vault(sealKey)),
        ) ?: return@withContext "stream failed to start (${CoreBridge.loadError})"
        try {
            val info = handle.info()
            // `httpRange` takes a length, `copyOfRange` a half-open end; keep
            // them consistent or the test fails for its own off-by-one.
            val first = httpRange(info.url, 100_000, 511)
            val second = httpRange(info.url, 0, 16)
            val a = plain.copyOfRange(100_000, 100_000 + 511)
            val b = plain.copyOfRange(0, 16)
            val ok = first != null && second != null &&
                first.contentEquals(a) && second.contentEquals(b)
            "HTTP ${info.contentType} · port ${info.port} · " +
                "${info.plaintextBytes} B plaintext · " +
                if (ok) "two ranges match (seek works)" else "RANGE MISMATCH"
        } finally {
            handle.shutdown()
        }
    } catch (t: Throwable) {
        "Streaming self-test FAILED (${t.javaClass.simpleName}: ${t.message})"
    } finally {
        runCatching { java.io.File(sealedPath).delete() }
    }
}

/** Fetch `len` bytes at `offset` from a loopback URL, or null on any failure. */
internal fun httpRange(url: String, offset: Long, len: Int): ByteArray? = try {
    val connection = java.net.URL(url).openConnection() as java.net.HttpURLConnection
    connection.setRequestProperty("Range", "bytes=$offset-${offset + len - 1}")
    connection.connectTimeout = 5000
    connection.readTimeout = 5000
    val code = connection.responseCode
    if (code != 206) {
        connection.disconnect()
        null
    } else {
        val bytes = connection.inputStream.use { it.readBytes() }
        connection.disconnect()
        bytes
    }
} catch (t: Throwable) {
    null
}

/**
 * The one promise the recovery feature makes, executed for real:
 * seal with key A → export a bundle under a passphrase → recover **without A**
 * → compare bytes.
 *
 * Deliberately uses a throwaway passphrase derived from nothing the user typed,
 * because this is a self-test, not the export flow. The exported bundle string
 * is never written to disk here.
 */
internal suspend fun runRecoveryDrill(): String = withContext(Dispatchers.IO) {
    val sealKey = KeystoreKeys.keyOrNull()
        ?: return@withContext "Keystore key unavailable — drill skipped"
    val dir = CoreBridge.cacheDirOrNull()
        ?: return@withContext "No cache dir — core not initialised"
    val plain = ByteArray(140_000) { ((it * 13) % 251).toByte() }
    val sealedPath = "$dir/drill.tgce"
    val recoveredPath = "$dir/drill.recovered"
    val passphrase = "drill passphrase 2026"
    try {
        app.tgcloud.drive.bridge.ffi.`encryptBytes`(
            plain,
            sealedPath,
            listOf(KeyInput.Vault(sealKey)),
            SealOptions(name = "drill.bin", mime = null, chunkSize = (64 * 1024).toUInt()),
        )
        val json = CoreBridge.exportRecovery(
            sealedPath = sealedPath,
            keys = listOf(KeyInput.Vault(sealKey)),
            bundlePassphrase = passphrase,
            nowMs = 1_765_400_000_000uL,
        ) ?: return@withContext "bundle export failed (${CoreBridge.loadError})"

        // Object counts come from the bundle itself, not from our optimism.
        val summary = CoreBridge.inspectRecovery(json)
            ?: return@withContext "bundle unreadable (${CoreBridge.loadError})"

        val recovered = CoreBridge.recoverWithBundle(
            bundleJson = json,
            sealedPath = sealedPath,
            bundlePassphrase = passphrase,
            outPath = recoveredPath,
        ) ?: return@withContext "recovery failed (${CoreBridge.loadError})"

        val expected = plain.copyOfRange(0, recovered.plaintextBytes.toInt())
        val got = java.io.File(recoveredPath).readBytes()
        val same = got.contentEquals(expected)
        "Recovery: ${summary.objectCount} object(s) in bundle, " +
            "${recovered.plaintextBytes} B recovered — " +
            if (same) "matches original" else "MISMATCH"
    } catch (t: Throwable) {
        "Recovery drill FAILED (${t.javaClass.simpleName}: ${t.message})"
    } finally {
        runCatching { java.io.File(sealedPath).delete() }
        runCatching { java.io.File(recoveredPath).delete() }
    }
}

/**
 * Seal → unseal the session row with a Keystore-derived key.
 *
 * Returns a sentence, never throws: this runs on a button press and must not
 * take the app down on a device whose Keystore is missing.
 */
internal suspend fun runVaultProbe(): String = withContext(Dispatchers.IO) {
    val sealKey = KeystoreKeys.keyOrNull()
        ?: return@withContext "Keystore key unavailable — refusing to store a session"
    val path = CoreBridge.databasePathOrEmpty()
    if (path.isEmpty()) {
        return@withContext "No database path — core not initialised"
    }
    val keys = SessionKeys(
        apiId = 1,
        apiHash = "keystore-probe", // not a credential; the call never touches the network
        sealKey = sealKey,
    )
    val ok = try {
        app.tgcloud.drive.bridge.ffi.`sealRoundTrip`(path, keys, "vault-probe")
    } catch (t: Throwable) {
        return@withContext "sealed session round-trip: FAILED (${t.javaClass.simpleName}: ${t.message})"
    }
    if (ok) "sealed session round-trip: OK (Keystore key)" else "sealed session round-trip: FAILED"
}

/**
 * Seal a small buffer with the Keystore key, read a sub-range back, and report
 * whether the bytes match. Uses the app cache dir so nothing lands in files.
 */
internal suspend fun runCryptoSelfTest(): String = withContext(Dispatchers.IO) {
    val sealKey = KeystoreKeys.keyOrNull()
        ?: return@withContext "Keystore key unavailable — encryption disabled"
    val dir = CoreBridge.cacheDirOrNull()
        ?: return@withContext "No cache dir — core not initialised"
    val plain = ByteArray(200_000) { (it % 251).toByte() }
    val sealedPath = "$dir/self-test.tgce"
    val outPath = "$dir/self-test.range"
    try {
        val info: SealedInfo = app.tgcloud.drive.bridge.ffi.`encryptBytes`(
            plain,
            sealedPath,
            listOf(KeyInput.Vault(sealKey)),
            SealOptions(name = "self-test.bin", mime = null, chunkSize = (64 * 1024).toUInt()),
        )
        val read = app.tgcloud.drive.bridge.ffi.`decryptRangeToFile`(
            sealedPath,
            100_000uL,
            512uL,
            listOf(KeyInput.Vault(sealKey)),
            outPath,
        )
        val got = java.io.File(outPath).readBytes()
        val expected = plain.copyOfRange(100_000, 100_512)
        val same = got.contentEquals(expected)
        "TGCE: ${info.records} record(s), ${info.totalBytes} B sealed, " +
            "${read.cipherLen} B read for a 512 B range — " +
            if (same) "range matches plaintext" else "RANGE MISMATCH"
    } catch (t: Throwable) {
        "TGCE self-test: FAILED (${t.javaClass.simpleName}: ${t.message})"
    } finally {
        runCatching { java.io.File(sealedPath).delete() }
        runCatching { java.io.File(outPath).delete() }
    }
}

/**
 * Seal → decrypt a whole file and compare the bytes.
 *
 * Deliberately bigger than one decryption window (4 MiB) so the multi-window
 * path is what gets exercised on the device, not a single-record shortcut. The
 * digest passed in is the *manifest-style* whole-file hash, so a decrypt that
 * produces the wrong bytes fails here even if it "succeeded".
 */
internal suspend fun runDecryptSelfTest(): String = withContext(Dispatchers.IO) {
    val sealKey = KeystoreKeys.keyOrNull()
        ?: return@withContext "Keystore key unavailable — decrypt skipped"
    val dir = CoreBridge.cacheDirOrNull()
        ?: return@withContext "No cache dir — core not initialised"
    val plain = ByteArray(6 * 1024 * 1024) { ((it * 17) % 251).toByte() }
    val sealedPath = "$dir/decrypt-test.tgce"
    val outPath = "$dir/decrypt-test.out"
    try {
        app.tgcloud.drive.bridge.ffi.`encryptBytes`(
            plain,
            sealedPath,
            listOf(KeyInput.Vault(sealKey)),
            SealOptions(name = "decrypt-test.bin", mime = null, chunkSize = (64 * 1024).toUInt()),
        )
        // Import path: an empty expectation means "decrypt, do not verify".
        // The verification is the byte comparison below, which is strictly
        // stronger than a digest match and needs no second pass over 6 MB.
        val written = CoreBridge.decryptFileToPath(
            sealedPath = sealedPath,
            outPath = outPath,
            keys = listOf(KeyInput.Vault(sealKey)),
            expectedSha256 = "",
        ) ?: return@withContext "decrypt failed (${CoreBridge.loadError})"
        val facts = CoreBridge.sealedFacts(sealedPath)
        val got = java.io.File(outPath).readBytes()
        val same = got.contentEquals(plain)
        "Decrypt: ${facts?.records ?: "?"} record(s), $written B written, " +
            "${got.size} B on disk — " +
            if (same) "bytes match plaintext" else "MISMATCH"
    } catch (t: Throwable) {
        "Decrypt self-test FAILED (${t.javaClass.simpleName}: ${t.message})"
    } finally {
        runCatching { java.io.File(sealedPath).delete() }
        runCatching { java.io.File(outPath).delete() }
    }
}

/**
 * One line describing the core. Kept as a pure function so unit tests can
 * assert the wording without a running device (see CoreStatusTextTest).
 *
 * ABI mismatch between the bridge constant and Rust is called out explicitly:
 * it means the APK was built from mismatched sources, which must never ship.
 */
internal fun coreStatusLine(status: CoreStatus?, probed: Boolean): String {
    if (!probed) return "Rust core: probing…"
    if (status == null) {
        val why = CoreBridge.loadError
        return if (why.isNullOrBlank()) {
            "Rust core: unavailable"
        } else {
            "Rust core: unavailable ($why)"
        }
    }
    // UniFFI maps Rust `u32` to Kotlin `UInt`; compare as Long so the check
    // holds regardless of the mapped width.
    val abi = if (status.bridgeVersion.toLong() == CoreBridge.BRIDGE_VERSION.toLong()) {
        "bridge v${status.bridgeVersion}"
    } else {
        "BRIDGE MISMATCH: app v${CoreBridge.BRIDGE_VERSION}, core v${status.bridgeVersion}"
    }
    val arch = if (status.arm64) "arm64" else "non-arm64"
    // A count that could not be read is NOT zero. Printing "0 session(s)" after
    // a failed read is the same bug as D-040 in a different place: a marker that
    // claims to measure something it never measured.
    val sessions = if (CoreBridge.statusCountFailed) {
        "session count unavailable"
    } else {
        "${status.storedSessions} session(s)"
    }
    return "Rust core: ready — ${status.coreVersion} · $arch · $abi · " +
        "$sessions · ${CoreBridge.nativeStatusLine()}"
}

/**
 * The name a picked document should be stored under.
 *
 * `OpenDocument` hands back a content URI whose last path segment is an opaque
 * number; a drive that shows "1234567" instead of "taxes.pdf" loses the one piece
 * of information the user needs to tell two files apart. The provider's display
 * name is the real name, and the fallback keeps the extension so a later download
 * still opens in the right app.
 */
/**
 * The size a picked document claims, or null when the provider does not say.
 *
 * `OpenableColumns.SIZE` is advisory — a provider may report 0 or nothing — so a null
 * here means "unknown", never "small". The caller checks again after reading.
 */
internal fun querySizeBytes(context: android.content.Context, uri: android.net.Uri): Long? =
    runCatching {
        context.contentResolver.query(uri, null, null, null, null)?.use { cursor ->
            if (!cursor.moveToFirst()) return@use null
            val index = cursor.getColumnIndex(android.provider.OpenableColumns.SIZE)
            if (index < 0 || cursor.isNull(index)) null else cursor.getLong(index)
        }
    }.getOrNull()

internal fun queryDisplayName(context: android.content.Context, uri: android.net.Uri): String? =
    runCatching {
        context.contentResolver.query(uri, null, null, null, null)?.use { cursor ->
            if (!cursor.moveToFirst()) return@use null
            val index = cursor.getColumnIndex(android.provider.OpenableColumns.DISPLAY_NAME)
            if (index < 0) null else cursor.getString(index)
        }
    }.getOrNull()
