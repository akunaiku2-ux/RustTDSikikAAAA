package app.tgcloud.drive

import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * Regression tests for D-039 — the second real-device failure.
 *
 * On the phone `System.loadLibrary("tg_ffi")` **succeeded** (the `.so` was in
 * the APK) but the first UniFFI call initialised JNA, which looked for
 * `libjnidispatch.so` for Android and found only the desktop variants. That
 * arrives as `UnsatisfiedLinkError` — a subclass of `Error`, **not** of
 * `Exception`.
 *
 * Consequences this locks down:
 * * every user-facing path must survive an `Error`, not just an `Exception`;
 * * the captured message must name the class, because
 *   `UnsatisfiedLinkError: (no message)` is otherwise indistinguishable from a
 *   bug of our own.
 */
class BridgeFailureGuardTest {

    @Test
    fun aGuardedStepSurvivesAnErrorNotJustAnException() {
        val out = runBlocking {
            guardedStep("probe") { throw UnsatisfiedLinkError("dlopen failed: libjnidispatch.so") }
        }
        assertTrue(out, out.contains("probe"))
        assertTrue("must name the class, not just the message", out.contains("UnsatisfiedLinkError"))
        assertTrue(out, out.contains("libjnidispatch.so"))
    }

    @Test
    fun aGuardedStepSurvivesAnErrorWithNoMessage() {
        // Exactly what the device reported: a null message.
        val out = runBlocking { guardedStep("probe") { throw StackOverflowError() } }
        assertTrue(out, out.contains("StackOverflowError"))
        assertTrue("a null message must not produce the string 'null'", out.contains("(no message)"))
    }

    @Test
    fun aGuardedStepPassesResultsThrough() {
        val out = runBlocking { guardedStep("probe") { "fine" } }
        assertEquals("fine", out)
    }

    @Test
    fun outOfMemoryIsAlsoReportedRatherThanFatal() {
        // Not hypothetical: sealing a 1.9 GB part can genuinely run out of heap,
        // and the diagnostics screen must say so instead of dying.
        val out = runBlocking { guardedStep("seal") { throw OutOfMemoryError("Java heap space") } }
        assertTrue(out, out.contains("OutOfMemoryError"))
    }
}
