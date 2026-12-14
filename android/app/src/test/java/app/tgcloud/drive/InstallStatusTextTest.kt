package app.tgcloud.drive

import android.content.pm.PackageInstaller
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * What the app tells a person after an in-place install.
 *
 * The failure this pins: the install result used to be delivered to a
 * `PendingIntent` aimed at MainActivity, which ignored it — so every outcome,
 * including Android refusing the update, looked identical: "Installing…" and then
 * the app came back unchanged. A rejection with no sentence is indistinguishable
 * from the update having worked and done nothing.
 */
class InstallStatusTextTest {

    @Test
    fun everyFailureStatus_producesASentenceThatIsNotSuccess() {
        val failures = listOf(
            PackageInstaller.STATUS_FAILURE,
            PackageInstaller.STATUS_FAILURE_ABORTED,
            PackageInstaller.STATUS_FAILURE_BLOCKED,
            PackageInstaller.STATUS_FAILURE_CONFLICT,
            PackageInstaller.STATUS_FAILURE_INCOMPATIBLE,
            PackageInstaller.STATUS_FAILURE_INVALID,
            PackageInstaller.STATUS_FAILURE_STORAGE,
        )
        for (status in failures) {
            val text = UpdateInstaller.statusText(status)
            assertTrue("status $status produced no text", text.isNotBlank())
            assertFalse(
                "status $status claims success: $text",
                text.startsWith("Installed"),
            )
        }
    }

    @Test
    fun aVersionConflict_namesTheVersionCode() {
        // The one refusal the user is most likely to meet, since it is exactly what
        // a non-rising versionCode causes. It must say so rather than "install
        // failed", which sends a person to look for a network problem.
        val text = UpdateInstaller.statusText(PackageInstaller.STATUS_FAILURE_CONFLICT)
        assertTrue(text, text.contains("versionCode"))
    }

    @Test
    fun anUnknownStatus_isNotReportedAsSuccess() {
        // A status added in a future Android must never read as a completed
        // install: the cost of being wrong here is a user who thinks their data
        // is on a build that never landed.
        val text = UpdateInstaller.statusText(9999)
        assertTrue(text, text.contains("unknown"))
        assertFalse(text, text.startsWith("Installed"))
    }

    @Test
    fun success_saysTheSessionIsUntouched() {
        // The whole point of an in-place update: no uninstall, so no sign-in
        // again. Saying it is the difference between the user expecting a login
        // prompt and not.
        val text = UpdateInstaller.statusText(PackageInstaller.STATUS_SUCCESS)
        assertTrue(text, text.contains("session"))
        assertTrue(text, text.startsWith("Installed"))
    }
}
