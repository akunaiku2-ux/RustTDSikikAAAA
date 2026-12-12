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
import app.tgcloud.drive.bridge.CoreBridge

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
    val busy = state.copy(busy = true, message = "Checking…", isError = false)
    return when (state.step) {
        LoginStep.Phone -> {
            val check = withContext(Dispatchers.IO) { CoreBridge.checkPhone(state.phone) }
                ?: return busy.copy(
                    busy = false,
                    message = "Rust core is not loaded, so the number cannot be checked.",
                    isError = true,
                )
            if (!check.ok) return busy.copy(busy = false, message = check.reason, isError = true)
            busy.copy(
                step = LoginStep.Code,
                phone = check.normalized,
                busy = false,
                message = "Number accepted. Sending the code needs the live " +
                    "connection (not wired yet — see docs/STATUS.md).",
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
            busy.copy(
                code = check.normalized,
                busy = false,
                message = "Code format is valid. Verifying it needs the live " +
                    "connection (not wired yet).",
                isError = false,
            )
        }
        LoginStep.Password -> {
            if (state.password.isEmpty()) {
                return busy.copy(busy = false, message = "Enter your two-factor password.", isError = true)
            }
            busy.copy(
                busy = false,
                message = "Password entered. The 2FA check needs the live " +
                    "connection (not wired yet).",
                isError = false,
            )
        }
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
) {
    var ui by remember { mutableStateOf(LoginUi()) }
    val actions = actionsFor(ui)
    val scope = rememberCoroutineScope()

    Column(
        modifier = modifier.fillMaxSize().padding(24.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp, Alignment.CenterVertically),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Text(
            text = when (ui.step) {
                LoginStep.Phone -> "Sign in to Telegram"
                LoginStep.Code -> "Enter the code Telegram sent"
                LoginStep.Password -> "Two-factor password"
            },
            style = MaterialTheme.typography.headlineSmall,
        )

        when (ui.step) {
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

        // Diagnostics + self-tests. The login flow is not wired to the network
        // yet; hiding the screens that *do* work behind an unreachable step
        // made the app look broken.
        Button(onClick = onOpenDiagnostics, modifier = Modifier.fillMaxWidth()) {
            Text("Diagnostics & self-tests")
        }
    }
}
