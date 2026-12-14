package app.tgcloud.drive

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * The two GitHub API shapes the updater reads, pinned as fixtures.
 *
 * Both were wrong in a way no compile error could catch, because both are string
 * matches against JSON the app never sees in a test — and both fail silently on a
 * phone, as "download failed".
 *
 * These call the *production* parsers, not copies of them: a test that reimplements
 * the logic it is checking passes when the real one is broken.
 */
class ApiShapeTest {

    private companion object {
        /** Trimmed real response from `.../ci.yml/runs?branch=…&status=success`. */
        const val RUNS = """
        {"total_count": 3, "workflow_runs": [
          {"id": 49230406812, "workflow_id": 291427430, "name": "ci",
           "url": "https://api.github.com/repos/akunaiku2-ux/RustTDSikikAAAA/actions/runs/49230406812",
           "head_sha": "f132829", "status": "completed", "conclusion": "success",
           "check_suite_id": 1493249228},
          {"id": 49228928647, "workflow_id": 291427430, "name": "ci",
           "url": "https://api.github.com/repos/akunaiku2-ux/RustTDSikikAAAA/actions/runs/49228928647",
           "head_sha": "0d5b1aa", "status": "completed", "conclusion": "success",
           "check_suite_id": 1493249228}
        ], "repository": {"id": 1493249228}}
        """
        /** Trimmed real response from `.../runs/<id>/artifacts`. */
        const val ARTIFACTS = """
        {"total_count": 3, "artifacts": [
          {"id": 16725465621, "name": "logs-rust-check", "expired": false,
           "archive_download_url": "https://api.github.com/repos/a/b/actions/artifacts/16725465621/zip"},
          {"id": 16724618831, "name": "tg-cloud-debug-arm64", "expired": false, "size_in_bytes": 22712176,
           "archive_download_url": "https://api.github.com/repos/a/b/actions/artifacts/16724618831/zip"},
          {"id": 16724000000, "name": "android-reports", "expired": false,
           "archive_download_url": "https://api.github.com/repos/a/b/actions/artifacts/16724000000/zip"}
        ]}
        """
    }

    @Test
    fun runIds_comeFromTheRunUrl_notFromAnyIdField() {
        assertEquals(
            listOf(49230406812L, 49228928647L),
            UpdateInstaller.runIdsFromListing(RUNS),
        )
    }

    @Test
    fun theNaiveIdPattern_isWhatWasWrong() {
        // Kept as the failing case, so the reason for the URL pattern survives
        // someone "simplifying" it back.
        val naive = Regex("\"id\"\\s*:\\s*(\\d+)").findAll(RUNS)
            .mapNotNull { it.groupValues.getOrNull(1)?.toLongOrNull() }
            .distinct()
            .toList()
        assertFalse("must not equal the truth", naive == UpdateInstaller.runIdsFromListing(RUNS))
        // Exactly what the pattern catches: the two real run ids, plus the
        // repository's own id. (`workflow_id` and `check_suite_id` do NOT match —
        // the pattern needs the closing quote — which is worth stating, because the
        // first version of this test asserted they did and failed.)
        assertEquals(
            listOf(49230406812L, 49228928647L, 1493249228L),
            naive,
        )
    }

    @Test
    fun theArtifactId_isTheApk_notTheFirstInTheList() {
        val v = UpdateInstaller.artifactFromListing(ARTIFACTS)
        assertEquals(UpdateInstaller.ArtifactVerdict.Usable(16724618831L), v)
    }

    @Test
    fun anExpiredArtifact_isRefusedBeforeTheDownload() {
        val expired = ARTIFACTS.replace(
            "\"name\": \"tg-cloud-debug-arm64\", \"expired\": false",
            "\"name\": \"tg-cloud-debug-arm64\", \"expired\": true",
        )
        val v = UpdateInstaller.artifactFromListing(expired)
        assertTrue("got $v", v is UpdateInstaller.ArtifactVerdict.Unusable)
        assertTrue((v as UpdateInstaller.ArtifactVerdict.Unusable).reason.contains("expired"))
    }

    @Test
    fun aRunWithoutTheApk_isRefused() {
        val logsOnly = """
        {"total_count": 1, "artifacts": [
          {"id": 16725465621, "name": "logs-rust-check", "expired": false}
        ]}
        """
        assertTrue(UpdateInstaller.artifactFromListing(logsOnly) is UpdateInstaller.ArtifactVerdict.Unusable)
    }
}
