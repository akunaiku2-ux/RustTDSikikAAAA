package app.tgcloud.drive.bridge

import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/**
 * The device-bound key that seals the Telegram session at rest.
 *
 * Why an HMAC key and not a "wrapped AES key": the Rust `SessionVault` (and the
 * TGCE container) need **32 raw bytes**, not a cipher object. Android Keystore
 * lets an `HmacSHA256` key produce a 32-byte MAC over a fixed label, and that
 * key can never leave the TEE/StrongBox. So:
 *
 * ```text
 * sealKey = HMAC-SHA256(keystoreKey, "tgcloud/session-seal/v1")
 * ```
 *
 * * The secret is device-bound: a copied database file will not open on
 *   another phone, which is the point of sealing at rest.
 * * The label is versioned, so rotating the derivation later does not require
 *   naming a new Keystore alias on existing installs.
 * * Nothing here is exportable. `getKey` returns `null` on a device whose
 *   Keystore is broken, and the caller must then refuse to persist a session
 *   rather than fall back to a constant key.
 *
 * **No plaintext fallback.** An earlier version of this app used a hard-coded
 * placeholder key ("device-probe-not-a-real-hash") for a diagnostics button;
 * that is exactly the failure mode this class exists to remove. If the
 * Keystore cannot give a key, `keyOrNull` returns null and the UI says so.
 */
object KeystoreKeys {
    /** Keystore alias; changing it orphans existing sealed sessions. */
    const val ALIAS = "tgcloud.session-seal.v1"

    /**
     * Fixed label the MAC is computed over. Bumping the suffix is the
     * supported way to rotate the derivation for *new* sessions.
     */
    const val LABEL = "tgcloud/session-seal/v1"

    /** Length Rust requires for a seal key (see `SessionKeys::seal_key`). */
    const val KEY_BYTES = 32

    /**
     * Load or create the 32-byte seal key, or null when the platform Keystore
     * is unusable (emulator without a secure lock screen, broken TEE).
     *
     * Safe to call from any thread; the Keystore serialises internally. May
     * block for tens of milliseconds, so call it from `Dispatchers.IO`.
     */
    fun keyOrNull(): ByteArray? = try {
        val secret = loadOrCreate()
        // HMAC over a fixed label: deterministic, 32 bytes, and the key itself
        // never leaves the Keystore.
        val mac = javax.crypto.Mac.getInstance("HmacSHA256")
        mac.init(secret)
        val derived = mac.doFinal(LABEL.toByteArray(Charsets.UTF_8))
        if (derived.size != KEY_BYTES) {
            null
        } else {
            derived
        }
    } catch (t: Throwable) {
        // KeyPermanentlyInvalidatedException, UnrecoverableKeyException,
        // StrongBoxUnavailableException, … all mean "no key here".
        null
    }

    /** True when [keyOrNull] would succeed. Cheaper to read in the UI. */
    fun isAvailable(): Boolean = keyOrNull() != null

    /**
     * Delete the key. Every sealed session becomes unreadable, which is what
     * logout-with-purge must do; a plain logout keeps the key.
     */
    fun delete() {
        runCatching { keyStore().deleteEntry(ALIAS) }
    }

    private fun keyStore(): KeyStore =
        KeyStore.getInstance(ANDROID_KEYSTORE).apply { load(null) }

    private fun loadOrCreate(): SecretKey {
        val store = keyStore()
        (store.getEntry(ALIAS, null) as? KeyStore.SecretKeyEntry)?.let { return it.secretKey }

        val generator = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_HMAC_SHA256, ANDROID_KEYSTORE)
        val spec = KeyGenParameterSpec.Builder(
            ALIAS,
            KeyProperties.PURPOSE_SIGN or KeyProperties.PURPOSE_VERIFY,
        )
            // No user-authentication requirement: the session is restored at
            // app start, before a biometric prompt could be shown. A stronger
            // variant (auth-bound key + prompt) is a product decision, noted in
            // docs/DECISION_LOG.md D-031.
            .setDigests(KeyProperties.DIGEST_SHA256)
            .build()
        generator.init(spec)
        return generator.generateKey()
    }

    private const val ANDROID_KEYSTORE = "AndroidKeyStore"

    /**
     * Encrypt small blobs (e.g. a passphrase-check token) with a Keystore AES
     * key. Not used for the session seal — the vault does its own XChaCha20 —
     * but the recovery bundle needs *something* to protect a one-line secret
     * on the way to the user's own storage.
     */
    fun encryptLocal(plaintext: ByteArray): ByteArray? = try {
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.ENCRYPT_MODE, aesKey())
        val iv = cipher.iv
        // Layout: [iv_len u8][iv][ciphertext||tag]
        byteArrayOf(iv.size.toByte()) + iv + cipher.doFinal(plaintext)
    } catch (t: Throwable) {
        null
    }

    /** Inverse of [encryptLocal]; null on any failure (never a partial result). */
    fun decryptLocal(blob: ByteArray): ByteArray? = try {
        if (blob.isEmpty()) {
            null
        } else {
            val ivLen = blob[0].toInt()
            val iv = blob.copyOfRange(1, 1 + ivLen)
            val body = blob.copyOfRange(1 + ivLen, blob.size)
            val cipher = Cipher.getInstance("AES/GCM/NoPadding")
            cipher.init(Cipher.DECRYPT_MODE, aesKey(), GCMParameterSpec(128, iv))
            cipher.doFinal(body)
        }
    } catch (t: Throwable) {
        null
    }

    private const val AES_ALIAS = "tgcloud.local-aes.v1"

    private fun aesKey(): SecretKey {
        val store = keyStore()
        (store.getEntry(AES_ALIAS, null) as? KeyStore.SecretKeyEntry)?.let { return it.secretKey }
        val generator =
            KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, ANDROID_KEYSTORE)
        generator.init(
            KeyGenParameterSpec.Builder(
                AES_ALIAS,
                KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT,
            )
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .setKeySize(256)
                .build(),
        )
        return generator.generateKey()
    }
}
