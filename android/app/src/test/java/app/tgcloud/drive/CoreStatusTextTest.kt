package app.tgcloud.drive

import app.tgcloud.drive.bridge.CoreBridge
import app.tgcloud.drive.bridge.ffi.CoreStatus
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * Pure-function tests for the home-screen status line. These run on the JVM
 * (no device, no native library) and pin the wording that F4 verification
 * relies on.
 */
class CoreStatusTextTest {

    private fun status(
        bridgeVersion: UInt = CoreBridge.BRIDGE_VERSION.toUInt(),
        coreVersion: String = "0.1.0",
        arm64: Boolean = true,
        storedSessions: ULong = 0uL
    ) = CoreStatus(
        bridgeVersion = bridgeVersion,
        coreVersion = coreVersion,
        arm64 = arm64,
        storedSessions = storedSessions
    )

    @Test
    fun beforeProbe_itSaysProbing() {
        assertEquals("Rust core: probing…", coreStatusLine(null, probed = false))
    }

    @Test
    fun healthyCore_reportsVersionArchAndSessions() {
        val line = coreStatusLine(status(storedSessions = 2uL), probed = true)
        assertTrue(line, line.startsWith("Rust core: ready"))
        assertTrue(line, line.contains("0.1.0"))
        assertTrue(line, line.contains("arm64"))
        assertTrue(line, line.contains("bridge v1"))
        assertTrue(line, line.contains("2 session(s)"))
    }

    @Test
    fun bridgeMismatch_isNeverSilent() {
        val line = coreStatusLine(status(bridgeVersion = 7u), probed = true)
        assertTrue(line, line.contains("BRIDGE MISMATCH"))
        assertTrue(line, line.contains("app v1"))
        assertTrue(line, line.contains("core v7"))
    }

    @Test
    fun missingCore_saysUnavailable() {
        val line = coreStatusLine(null, probed = true)
        assertTrue(line, line.startsWith("Rust core: unavailable"))
    }

    @Test
    fun sessionCount_isFormattedFromRustNumbers() {
        val line = coreStatusLine(status(storedSessions = 0uL), probed = true)
        assertTrue(line, line.contains("0 session(s)"))
    }

    @Test
    fun aFailedCount_neverLooksLikeZero() {
        // A real "0" and "could not read" are different facts. The device showed
        // "0 session(s)" after a sign-in and it was read as "no session stored",
        // which is exactly the ambiguity this test forbids.
        CoreBridge.markStatusCountFailedForTest(true)
        try {
            val line = coreStatusLine(status(storedSessions = 0uL), probed = true)
            assertTrue(line, line.contains("session count unavailable"))
            assertFalse(line, line.contains("0 session(s)"))
        } finally {
            CoreBridge.markStatusCountFailedForTest(false)
        }
    }
}
