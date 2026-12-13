package app.tgcloud.drive

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * Whether a persisted channel may be restored for the account that is open now.
 *
 * This guards a wrong-upload bug, not a convenience bug: `access_hash` belongs to
 * a login, so a target saved under account A and restored under account B would
 * point at a channel B never fetched — and the upload would go somewhere
 * unintended instead of failing.
 */
class UploadTargetStoreTest {

    @Test
    fun sameAccount_isRestored() {
        assertTrue(UploadTargetStore.matchesAccount("6137268747", "6137268747"))
    }

    @Test
    fun differentAccount_isRefused() {
        assertFalse(UploadTargetStore.matchesAccount("6137268747", "555000111"))
    }

    @Test
    fun aTargetWithNoRecordedAccount_isAllowed() {
        // Saved by an older build; the one-use rule is what limits its lifetime.
        assertTrue(UploadTargetStore.matchesAccount("", "6137268747"))
    }

    @Test
    fun anUnknownCurrentAccount_doesNotBlockAStoredTarget() {
        // Before the session reports an id there is nothing to contradict.
        assertTrue(UploadTargetStore.matchesAccount("6137268747", null))
    }
}
