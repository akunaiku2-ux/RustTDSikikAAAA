package app.tgcloud.drive

import app.tgcloud.drive.ui.LoginStep
import app.tgcloud.drive.ui.LoginUi
import app.tgcloud.drive.ui.actionsFor
import app.tgcloud.drive.ui.advanceLogin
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
    fun anUnloadedCore_blocksAdvancingWithAnHonestMessage() {
        val next = runBlocking { advanceLogin(LoginUi(phone = "+31612345678")) }
        assertEquals(LoginStep.Phone, next.step)
        assertTrue(next.isError)
        assertTrue(
            next.message,
            next.message.contains("not loaded") || next.message.contains("core"),
        )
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
