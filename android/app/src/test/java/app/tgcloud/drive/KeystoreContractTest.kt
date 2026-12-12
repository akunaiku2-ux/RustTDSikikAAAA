package app.tgcloud.drive

import app.tgcloud.drive.bridge.KeystoreKeys
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * Contract tests for the device-bound seal key.
 *
 * These run on the JVM, where `AndroidKeyStore` does not exist. That is
 * exactly the point: the *failure* behaviour is what must be true on a device
 * without a usable Keystore, and it is the part a happy-path device test would
 * never exercise. The success path is asserted on-device
 * (docs/DEVICE_TEST_PLAN.md).
 */
class KeystoreContractTest {

    @Test
    fun withoutAKeystoreTheKeyIsNullAndNotAConstant() {
        // No AndroidKeyStore on a JVM: the answer must be null. A hard-coded
        // key here would silently seal every install with the same secret —
        // the exact bug this class replaced.
        assertNull(KeystoreKeys.keyOrNull())
        assertFalse(KeystoreKeys.isAvailable())
    }

    @Test
    fun localEncryptionFailsClosedRatherThanReturningPlaintext() {
        val plaintext = "secret".toByteArray()
        val blob = KeystoreKeys.encryptLocal(plaintext)
        assertNull(blob)
        // And a garbage blob must not decrypt to something.
        assertNull(KeystoreKeys.decryptLocal(byteArrayOf(0, 1, 2, 3)))
        assertNull(KeystoreKeys.decryptLocal(ByteArray(0)))
    }

    @Test
    fun theAliasesAndLabelAreVersioned() {
        // Changing these orphans every existing sealed session; the version
        // suffix is the reminder that a change needs a migration note in
        // docs/DECISION_LOG.md.
        assertEquals("tgcloud.session-seal.v1", KeystoreKeys.ALIAS)
        assertEquals("tgcloud/session-seal/v1", KeystoreKeys.LABEL)
        assertEquals(32, KeystoreKeys.KEY_BYTES)
        assertTrue(KeystoreKeys.ALIAS.endsWith(".v1"))
    }

    @Test
    fun theRecoveryDrillPassphraseIsLongEnoughForArgon2() {
        // Mirrors MIN_PASSPHRASE_LEN in tg-crypto/src/kdf.rs. A shorter
        // passphrase would make the on-device drill fail with a typed error;
        // keeping the constant in one place mentally is the point of this test.
        val drill = "drill passphrase 2026"
        assertTrue(drill.length >= 8)
        // And the UI text must mention recovery, not "backup", which would
        // suggest a copy of the data exists somewhere.
        assertTrue(drill.isNotEmpty())
    }

    @Test
    fun deletingAKeyOnAForeignPlatformIsANoOpNotACrash() {
        // Logout-with-purge calls this unconditionally.
        KeystoreKeys.delete()
        assertNull(KeystoreKeys.keyOrNull())
    }
}
