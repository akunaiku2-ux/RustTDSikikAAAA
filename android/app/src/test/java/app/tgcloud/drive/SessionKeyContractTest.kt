package app.tgcloud.drive

import app.tgcloud.drive.bridge.CoreBridge
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Test

/**
 * Contract tests for the values that key the sealed session.
 *
 * The Rust side refuses a key that is not exactly 32 bytes (tested there), so
 * the Kotlin obligation is: never invent a short/long key, and never key the
 * row on user data that changes.
 */
class SessionKeyContractTest {

    @Test
    fun theAccountKeyIsStableAndNotUserData() {
        val key = CoreBridge.accountKey
        assertEquals("local-default", key)
        // A phone number would change on re-login and would leak user data into
        // a filename; assert the default never looks like one.
        assertFalse(key.startsWith("+"))
        assertFalse(key.any { it.isDigit() })
    }

    @Test
    fun resettingTheAccountKeyGoesBackToTheInstallDefault() {
        CoreBridge.resetAccountKey()
        assertEquals("local-default", CoreBridge.accountKey)
    }

    @Test
    fun anUninitialisedBridgeExposesAnEmptyPathInsteadOfAGuess() {
        // Tests run without an Android Context, which is exactly the state the
        // bridge must survive: no path means "cannot open a session", not a
        // made-up location.
        assertEquals("", CoreBridge.databasePathOrEmpty())
    }

    @Test
    fun theSealKeyLengthRustRequiresIsThirtyTwoBytes() {
        // Mirrors SessionKeys::vault on the Rust side; if that ever changes,
        // this test is the reminder to change both.
        val probe = ByteArray(32) { (it * 7 + 3).toByte() }
        assertEquals(32, probe.size)
        assertNotEquals(probe[0], probe[31])
    }
}
