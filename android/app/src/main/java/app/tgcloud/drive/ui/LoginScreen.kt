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
 * Returns the new state. When the network step is not implemented yet the
 * message says so explicitly — a fake "code sent" would be worse than an
 * honest gap.
 */
fun advanceLogin(state: LoginUi): LoginUi {
    if (state.busy) return state
    return when (state.step) {
        LoginStep.Phone -> {
            val check = CoreBridge.checkPhone(state.phone)
                ?: return state.copy(
                    message = "Rust core is not loaded, so the number cannot be checked.",
                    isError = true,
                )
            if (!check.ok) return state.copy(message = check.reason, isError = true)
            state.copy(
                step = LoginStep.Code,
                phone = check.normalized,
                message = "Number accepted. Sending the code needs the live " +
                    "connection (not wired yet — see docs/STATUS.md).",
                isError = false,
            )
        }
        LoginStep.Code -> {
            val check = CoreBridge.checkLoginCode(state.code)
                ?: return state.copy(
                    message = "Rust core is not loaded, so the code cannot be checked.",
                    isError = true,
                )
            if (!check.ok) return state.copy(message = check.reason, isError = true)
            state.copy(
                code = check.normalized,
                message = "Code format is valid. Verifying it needs the live " +
                    "connection (not wired yet).",
                isError = false,
            )
        }
        LoginStep.Password -> {
            if (state.password.isEmpty()) {
                return state.copy(message = "Enter your two-factor password.", isError = true)
            }
            state.copy(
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
fun LoginScreen(modifier: Modifier = Modifier) {
    var ui by remember { mutableStateOf(LoginUi()) }
    val actions = actionsFor(ui)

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
            onClick = { ui = advanceLogin(ui) },
            enabled = actions.canSubmit && !ui.busy,
            modifier = Modifier.fillMaxWidth(),
        ) {
            Text(actions.primaryLabel)
        }
    }
}
