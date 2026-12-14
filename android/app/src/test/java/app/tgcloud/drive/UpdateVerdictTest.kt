package app.tgcloud.drive

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * When a downloaded APK may be installed over this one.
 *
 * Every refusal here prevents a specific confusing outcome: an installer that
 * rejects the package with a system message, a pointless reinstall, or "install
 * failed" caused by an HTML error page saved under an `.apk` name.
 */
class UpdateVerdictTest {

    private val app = "app.tgcloud.drive.agent"

    @Test
    fun aNewerBuildOfThisApp_isReady() {
        assertEquals(
            UpdateInstaller.Verdict.Ready(43),
            UpdateInstaller.verdict(app, app, 43, 42)
        )
    }

    @Test
    fun theSameBuild_isRefusedAsUpToDate() {
        val v = UpdateInstaller.verdict(app, app, 42, 42)
        assertTrue("got $v", v is UpdateInstaller.Verdict.Refuse)
        assertTrue((v as UpdateInstaller.Verdict.Refuse).reason.contains("up to date"))
    }

    @Test
    fun buildOneOverBuildOne_isRefused_andThatIsWhyTheVersionMustRise() {
        // The regression this pins: `versionCode` used to be the literal 1 in
        // build.gradle.kts, so every CI build claimed to be build 1, the updater
        // compared 1 <= 1, and it refused every update it ever downloaded. The
        // verdict was right; the input was a constant.
        //
        // The rule stays as it is — Android itself refuses a non-increasing
        // versionCode, so an installer that allowed it would only fail later, in
        // the system dialog. What must not happen is the *build* shipping a
        // constant, and CI now reads the versionCode back out of the APK and
        // fails the run if it is not greater than 1.
        assertTrue(
            UpdateInstaller.verdict(app, app, 1, 1) is UpdateInstaller.Verdict.Refuse
        )
    }

    @Test
    fun anOlderBuild_isRefused() {
        assertTrue(UpdateInstaller.verdict(app, app, 41, 42) is UpdateInstaller.Verdict.Refuse)
    }

    @Test
    fun aBuildForAnotherPackage_isRefused() {
        // The release app and the `.agent` build are different installs; the
        // system would refuse this and it would look like a broken updater.
        val v = UpdateInstaller.verdict("app.tgcloud.drive", app, 43, 42)
        assertTrue("got $v", v is UpdateInstaller.Verdict.Refuse)
        assertTrue((v as UpdateInstaller.Verdict.Refuse).reason.contains("app.tgcloud.drive,"))
    }

    @Test
    fun aFileThatIsNotAnApk_isRefusedWithThatSentence() {
        val v = UpdateInstaller.verdict(null, app, null, 42)
        assertTrue("got $v", v is UpdateInstaller.Verdict.Refuse)
        assertEquals(
            "the download is not an APK",
            (v as UpdateInstaller.Verdict.Refuse).reason
        )
    }

    @Test
    fun aMissingVersionCode_isRefused() {
        val v = UpdateInstaller.verdict(app, app, null, 42)
        assertTrue((v as UpdateInstaller.Verdict.Refuse).reason.contains("version code"))
    }
}
