package app.tgcloud.drive.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.Button
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.rememberCoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.unit.dp
import app.tgcloud.drive.ApiCredentials
import app.tgcloud.drive.bridge.KeystoreKeys
import app.tgcloud.drive.bridge.CoreBridge
import app.tgcloud.drive.bridge.ffi.LoginStepResult
import app.tgcloud.drive.bridge.ffi.SessionHandle

/**
 * Steps of the login flow. Kept as a plain enum so the whole screen is a pure
 * function of `(step, input, message)` and can be unit-tested on the JVM.
 */
enum class LoginStep { Phone, Code, Password }

/**
 * Pure state machine for the login screen.
 *
 * Why not a ViewModel with side effects: the validation rules already live in
 * Rust ([CoreBridge.checkPhone] / [checkLoginCode]) and the network steps are
 * not wired yet, so a class that pretends to be mid-login would be lying. This
 * type only advances when a step is *known* to be complete.
 */
data class LoginUi(
    val step: LoginStep = LoginStep.Phone,
    val phone: String = "",
    val code: String = "",
    val password: String = "",
    val message: String = "",
    val isError: Boolean = false,
    val busy: Boolean = false,
    /** Telegram's own hint for the 2FA prompt, when it sent one. */
    val passwordHint: String? = null,
    /** Set once the flow completes; the screen then shows who signed in. */
    val accountId: String? = null,
)

/** What the screen should do for a given step; the UI only renders it. */
data class LoginActions(
    val primaryLabel: String,
    val canSubmit: Boolean,
)

/**
 * Decide the next state after the user pressed the primary button.
 *
 * **Suspended, not blocking.** The first version of this function called the
 * native bridge directly from a Compose click handler. On a real device that
 * force-closed the app the moment "Continue" was pressed: the click ran on the
 * UI thread, the very first call loads a ~19 MB JNA-backed library, and a
 * handler that slow is not survivable in a frame. Every call that can touch
 * native code now hops to [Dispatchers.IO] and the button stays disabled while
 * it runs (see `docs/DECISION_LOG.md` D-038).
 *
 * When the network step is not implemented yet the message says so explicitly —
 * a fake "code sent" would be worse than an honest gap.
 */
suspend fun advanceLogin(state: LoginUi): LoginUi {
    if (state.busy) return state
    val busy = state.copy(busy = true, message = "Working…", isError = false)
    return when (state.step) {
        LoginStep.Phone -> {
            // 1. Local validation first: a mistyped number must fail without a
            //    round trip, and identically to every other screen.
            val check = withContext(Dispatchers.IO) { CoreBridge.checkPhone(state.phone) }
                ?: return busy.copy(
                    busy = false,
                    message = "Rust core is not loaded, so the number cannot be checked.",
                    isError = true,
                )
            if (!check.ok) return busy.copy(busy = false, message = check.reason, isError = true)

            // 2. Credentials come from the build, never from the screen. With
            //    none configured the honest answer is a refusal, not a request
            //    Telegram would reject for reasons the user cannot see.
            val keys = credentials()
                ?: return busy.copy(
                    busy = false,
                    message = ApiCredentials.missingReason(),
                    isError = true,
                )

            // 3. Open the session once; the login token lives inside it.
            val handle = CoreBridge.ensureSession(keys)
                ?: return busy.copy(
                    busy = false,
                    message = "Could not open the Telegram session " +
                        "(${CoreBridge.loadError ?: "no database path"}).",
                    isError = true,
                )
            if (CoreBridge.isAuthorized()) {
                return busy.copy(
                    step = LoginStep.Phone,
                    busy = false,
                    accountId = accountIdOrNull(handle),
                    message = "Already signed in; open Diagnostics for the self-tests.",
                    isError = false,
                )
            }

            // 4. The real request. Every failure comes back as a result.
            val result = CoreBridge.requestLoginCode(check.normalized, ApiCredentials.apiHash)
                ?: return busy.copy(
                    busy = false,
                    message = "The login request could not run " +
                        "(${CoreBridge.loadError ?: "session closed"}).",
                    isError = true,
                )
            if (result.step == "error") {
                return busy.copy(
                    busy = false,
                    message = describeLoginError(result),
                    isError = true,
                )
            }
            busy.copy(
                step = LoginStep.Code,
                phone = check.normalized,
                busy = false,
                message = "Code sent. Check Telegram (or SMS) and type it here.",
                isError = false,
            )
        }
        LoginStep.Code -> {
            val check = withContext(Dispatchers.IO) { CoreBridge.checkLoginCode(state.code) }
                ?: return busy.copy(
                    busy = false,
                    message = "Rust core is not loaded, so the code cannot be checked.",
                    isError = true,
                )
            if (!check.ok) return busy.copy(busy = false, message = check.reason, isError = true)

            val result = CoreBridge.submitLoginCode(check.normalized)
                ?: return busy.copy(
                    busy = false,
                    message = "The code could not be submitted " +
                        "(${CoreBridge.loadError ?: "session closed"}).",
                    isError = true,
                )
            when (result.step) {
                "done" -> {
                    // The row is stored under a placeholder id until now; give it
                    // the real one so the UI and any second account are correct.
                    val adopted = result.accountId?.let { CoreBridge.adoptAccountId(it) }
                    busy.copy(
                        code = check.normalized,
                        busy = false,
                        accountId = result.accountId,
                        message = "Signed in." +
                            (result.accountId?.let { " Account $it." } ?: "") +
                            (if (adopted == null) {
                                " The session is stored under a temporary id."
                            } else ""),
                        isError = false,
                    )
                }
                "password_required" -> busy.copy(
                    step = LoginStep.Password,
                    code = check.normalized,
                    passwordHint = result.passwordHint,
                    busy = false,
                    message = result.passwordHint?.let { "Two-step verification. Hint: $it" }
                        ?: "Two-step verification is on. Enter your password.",
                    isError = false,
                )
                else -> busy.copy(
                    busy = false,
                    message = describeLoginError(result),
                    isError = true,
                )
            }
        }
        LoginStep.Password -> {
            if (state.password.isEmpty()) {
                return busy.copy(
                    busy = false,
                    message = "Enter your two-factor password.",
                    isError = true,
                )
            }
            val result = CoreBridge.submitPassword(state.password)
                ?: return busy.copy(
                    busy = false,
                    message = "The password could not be submitted " +
                        "(${CoreBridge.loadError ?: "session closed"}).",
                    isError = true,
                )
            when (result.step) {
                "done" -> {
                    val adopted = result.accountId?.let { CoreBridge.adoptAccountId(it) }
                    busy.copy(
                        password = "", // never keep it in UI state after a success
                        busy = false,
                        accountId = result.accountId,
                        message = "Signed in." +
                            (result.accountId?.let { " Account $it." } ?: "") +
                            (if (adopted == null) {
                                " The session is stored under a temporary id."
                            } else ""),
                        isError = false,
                    )
                }
                "password_required" -> busy.copy(
                    password = "",
                    busy = false,
                    message = "Telegram asked for the password again. " +
                        "Check it and try once more.",
                    isError = true,
                )
                else -> busy.copy(
                    password = "",
                    busy = false,
                    message = describeLoginError(result),
                    isError = true,
                )
            }
        }
    }
}

/** The 32-byte Keystore seal key plus the build's API credentials, or null. */
private fun credentials(): app.tgcloud.drive.bridge.ffi.SessionKeys? {
    val sealKey = KeystoreKeys.keyOrNull() ?: return null
    return ApiCredentials.sessionKeys(sealKey)
}

/** The account id string from an open session, if the core can report one. */
private fun accountIdOrNull(handle: SessionHandle): String? = try {
    handle.account().accountId.takeIf { it.isNotBlank() }
} catch (t: Throwable) {
    null
}

/** One sentence for a failed login step. Never echoes the code or password. */
internal fun describeLoginError(result: LoginStepResult): String {
    val when_ = result.retryAfterSecs?.let { " Try again in ${it}s." } ?: ""
    return when (result.errorKind) {
        "rate-limit" -> "Telegram is rate-limiting sign-in.$when_"
        "auth" -> "Telegram rejected the session; restart the app and try again.$when_"
        "permanent" -> "Telegram refused: ${result.message}$when_"
        "transient" -> "Network problem (${result.message}).$when_"
        else -> "${result.message}$when_"
    }
}

/** Labels for the current step, independent of Compose. */
fun actionsFor(state: LoginUi): LoginActions = when (state.step) {
    LoginStep.Phone -> LoginActions("Continue", state.phone.isNotBlank())
    LoginStep.Code -> LoginActions("Verify", state.code.isNotBlank())
    LoginStep.Password -> LoginActions("Sign in", state.password.isNotEmpty())
}

@Composable
fun LoginScreen(
    modifier: Modifier = Modifier,
    onOpenDiagnostics: () -> Unit = {},
    onOpenChannelPicker: () -> Unit = {},
) {
    var ui by remember { mutableStateOf(LoginUi()) }
    val actions = actionsFor(ui)
    val scope = rememberCoroutineScope()

    // Restore a stored session on launch.
    //
    // Without this the app always started at "sign in", even though the sealed
    // session was sitting in the database: the user was asked to log in again on
    // every cold start, and the only way back in was another login code. The
    // session row is the source of truth, not in-memory state.
    LaunchedEffect(Unit) {
        if (ui.accountId != null) return@LaunchedEffect
        val ids = CoreBridge.storedAccountIds()
        if (ids.isEmpty()) return@LaunchedEffect
        val keys = credentials()
        if (keys == null) {
            // Nothing to restore *with*, and that is worth saying: silently
            // showing "sign in" is how a working session looks broken.
            ui = ui.copy(message = "Stored session found, but this build has no credentials.")
            return@LaunchedEffect
        }
        val handle = CoreBridge.ensureSession(keys)
        if (handle == null) {
            // Never silent: a launch that cannot restore must say where it
            // stopped, or the screen claims "sign in" while a session sits there.
            val why = CoreBridge.loadError?.takeIf { it.startsWith("ensureSession") }
                ?: "stored session could not be opened"
            ui = ui.copy(message = "Could not restore the stored session: $why")
            return@LaunchedEffect
        }
        if (!CoreBridge.isAuthorized()) {
            ui = ui.copy(message = "Stored session is no longer authorized by Telegram; sign in again.")
            return@LaunchedEffect
        }
        ui = ui.copy(accountId = accountIdOrNull(handle) ?: ids.first(), message = "")
    }

    Column(
        modifier = modifier.fillMaxSize().padding(24.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp, Alignment.CenterVertically),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Text(
            text = when {
                ui.accountId != null -> "Signed in"
                ui.step == LoginStep.Phone -> "Sign in to Telegram"
                ui.step == LoginStep.Code -> "Enter the code Telegram sent"
                else -> "Two-factor password"
            },
            style = MaterialTheme.typography.headlineSmall,
        )

        // Once signed in, the form has nothing left to collect. Hiding it stops
        // a stray tap from starting a second login over a working session.
        if (ui.accountId != null) {
            Text(
                text = "Account ${ui.accountId} is connected. Use Diagnostics " +
                    "to run the device self-tests against the real core.",
                style = MaterialTheme.typography.bodyMedium,
            )
        }

        when (if (ui.accountId != null) null else ui.step) {
            null -> Unit
            LoginStep.Phone -> OutlinedTextField(
                value = ui.phone,
                onValueChange = { ui = ui.copy(phone = it, message = "", isError = false) },
                label = { Text("Phone (+country code)") },
                singleLine = true,
                keyboardOptions = KeyboardOptions(
                    keyboardType = KeyboardType.Phone,
                    imeAction = ImeAction.Done,
                ),
                modifier = Modifier.fillMaxWidth(),
            )

            LoginStep.Code -> OutlinedTextField(
                value = ui.code,
                onValueChange = { ui = ui.copy(code = it, message = "", isError = false) },
                label = { Text("Login code") },
                singleLine = true,
                keyboardOptions = KeyboardOptions(
                    keyboardType = KeyboardType.Number,
                    imeAction = ImeAction.Done,
                ),
                modifier = Modifier.fillMaxWidth(),
            )

            LoginStep.Password -> OutlinedTextField(
                value = ui.password,
                onValueChange = {
                    ui = ui.copy(password = it, message = "", isError = false)
                },
                label = { Text("Password") },
                singleLine = true,
                visualTransformation = PasswordVisualTransformation(),
                keyboardOptions = KeyboardOptions(
                    keyboardType = KeyboardType.Password,
                    imeAction = ImeAction.Done,
                ),
                modifier = Modifier.fillMaxWidth(),
            )
        }

        if (ui.message.isNotEmpty()) {
            Text(
                text = ui.message,
                style = MaterialTheme.typography.bodySmall,
                color = if (ui.isError) {
                    MaterialTheme.colorScheme.error
                } else {
                    MaterialTheme.colorScheme.onSurfaceVariant
                },
            )
        }

        // Only when there is something to submit. The submit button used to sit
        // outside this check, so a signed-in screen still showed a disabled
        // "Continue" — a leftover form offering to start a second login over a
        // working session. The field was hidden; its button was not.
        if (ui.accountId == null) {
            Button(
                onClick = {
                    // Never call into the bridge from the click itself; the work is
                    // suspended and may load the native library on first use.
                    val snapshot = ui
                    scope.launch { ui = advanceLogin(snapshot) }
                },
                enabled = actions.canSubmit && !ui.busy,
                modifier = Modifier.fillMaxWidth(),
            ) {
                Text(if (ui.busy) "Working…" else actions.primaryLabel)
            }
        }

        // Only meaningful when signed in: it asks Telegram for the channel list.
        if (ui.accountId != null) {
            Button(onClick = onOpenChannelPicker, modifier = Modifier.fillMaxWidth()) {
                Text("Choose upload channel")
            }
        }

        // Diagnostics + self-tests. The login flow is not wired to the network
        // yet; hiding the screens that *do* work behind an unreachable step
        // made the app look broken.
        Button(onClick = onOpenDiagnostics, modifier = Modifier.fillMaxWidth()) {
            Text("Diagnostics & self-tests")
        }
    }
}
