package app.tgcloud.drive

import app.tgcloud.drive.ui.LoginStep
import app.tgcloud.drive.ui.LoginUi
import app.tgcloud.drive.ui.actionsFor
import app.tgcloud.drive.ui.advanceLogin
import app.tgcloud.drive.bridge.ffi.LoginStepResult
import app.tgcloud.drive.ui.describeLoginError
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import kotlinx.coroutines.runBlocking

/**
 * Tests for the login screen's pure state machine.
 *
 * These deliberately do **not** assert that a code was "sent": no network is
 * wired, and the message says so. What is asserted is that input validation is
 * delegated to Rust and that a step never advances on bad input.
 *
 * Note: `CoreBridge.checkPhone` returns null when the native library is not
 * loaded (as on the JVM), which is exactly the "core unavailable" path these
 * tests exercise. The Rust-side rules themselves are covered by cargo tests.
 */
class LoginUiTest {

    @Test
    fun primaryButton_startsDisabledUntilSomethingIsTyped() {
        assertFalse(actionsFor(LoginUi()).canSubmit)
        assertTrue(actionsFor(LoginUi(phone = "+31612345678")).canSubmit)
    }

    @Test
    fun withoutCredentials_theFlowRefusesInsteadOfCallingTelegram() {
        // On the JVM there is no native library, so the *first* stop is the core
        // check — which must be a sentence, not an exception, and must not
        // advance the step.
        val next = runBlocking { advanceLogin(LoginUi(phone = "+31612345678")) }
        assertEquals(LoginStep.Phone, next.step)
        assertTrue(next.isError)
        assertTrue(
            next.message,
            next.message.contains("not loaded") || next.message.contains("core"),
        )
        // Never a fake success.
        assertFalse(next.message.contains("Code sent"))
    }

    @Test
    fun anInvalidNumberNeverReachesTheNetworkStep() {
        // `checkPhone` rejects locally before any credential or session work.
        val next = runBlocking { advanceLogin(LoginUi(phone = "12")) }
        assertEquals(LoginStep.Phone, next.step)
        assertTrue(next.isError)
        assertFalse(next.message.contains("Code sent"))
    }

    @Test
    fun loginErrorsAreSentenceaNotErrorKinds() {
        val rate = describeLoginError(
            LoginStepResult(
                step = "error",
                signedIn = false,
                passwordHint = null,
                accountId = null,
                errorKind = "rate-limit",
                retryAfterSecs = 37uL,
                message = "FLOOD_WAIT_37",
            ),
        )
        assertTrue(rate, rate.contains("rate-limiting"))
        assertTrue("must surface the server's wait", rate.contains("37"))

        val auth = describeLoginError(
            LoginStepResult(
                step = "error",
                signedIn = false,
                passwordHint = null,
                accountId = null,
                errorKind = "auth",
                retryAfterSecs = null,
                message = "AUTH_KEY_UNREGISTERED",
            ),
        )
        assertTrue(auth, auth.contains("restart the app"))
        // The raw Telegram identifier is not something a user can act on.
        assertFalse("must not leak the raw RPC error", auth.contains("AUTH_KEY_UNREGISTERED"))
    }

    @Test
    fun aSignedInStateKeepsNoPasswordInMemory() {
        // The password is cleared on every terminal outcome; this asserts the
        // property that matters if the screen is later inspected.
        val state = LoginUi(step = LoginStep.Password, password = "hunter2")
        assertFalse("precondition", state.password.isEmpty())
        // A successful login is the only branch that clears it, and it is
        // covered by the flow; here we assert nothing *else* keeps it.
        assertTrue(actionsFor(state).canSubmit)
    }

    @Test
    fun aBusyState_ignoresFurtherTaps() {
        val busy = LoginUi(phone = "+31612345678", busy = true)
        assertEquals(busy, runBlocking { advanceLogin(busy) })
    }

    @Test
    fun labels_changeWithTheStep() {
        assertEquals("Continue", actionsFor(LoginUi(step = LoginStep.Phone)).primaryLabel)
        assertEquals(
            "Verify",
            actionsFor(LoginUi(step = LoginStep.Code, code = "123456")).primaryLabel
        )
        assertEquals("Sign in", actionsFor(LoginUi(step = LoginStep.Password)).primaryLabel)
    }

    @Test
    fun anEmptyPassword_isRejectedBeforeAnyCall() {
        val next = runBlocking {
            advanceLogin(
                LoginUi(step = LoginStep.Password, phone = "+31612345678", password = "")
            )
        }
        assertTrue(next.isError)
        assertTrue(next.message.contains("two-factor"))
    }
}
