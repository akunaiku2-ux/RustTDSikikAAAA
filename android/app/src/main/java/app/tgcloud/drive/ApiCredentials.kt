package app.tgcloud.drive

import app.tgcloud.drive.bridge.ffi.SessionKeys

/**
 * The Telegram API credentials, read **only** from the build.
 *
 * ## Why they are not in the repository
 *
 * `api_hash` is a credential: anyone holding it can build a client that speaks
 * as this application. This repository is public, so a committed hash would be
 * a published hash. Gradle injects both values from environment variables at
 * build time (see `android/app/build.gradle.kts`), CI supplies them from
 * repository secrets, and **nothing here has a default**.
 *
 * ## What happens with no credentials
 *
 * [isConfigured] is false and [sessionKeys] returns null. The login screen then
 * refuses to call the network at all and says so in one sentence. Refusing is
 * deliberate: a "continue anyway" path with an empty hash would send a request
 * Telegram rejects, and the user would read that as *their* mistake.
 *
 * `api_id`/`api_hash` are **not** the phone number or the login code. Those are
 * typed by the user into the login screen and are never read from here.
 */
object ApiCredentials {
    /** Numeric API id from my.telegram.org; 0 means "not configured". */
    val apiId: Int = BuildConfig.TG_API_ID

    /** API hash from my.telegram.org; empty means "not configured". */
    val apiHash: String = BuildConfig.TG_API_HASH

    /**
     * True when both values are present and plausible.
     *
     * `api_id` must be positive and `api_hash` is 32 hex characters. Telegram is
     * stricter than this, but a value that fails these checks was never going to
     * work, and failing locally keeps a pointless request off the network.
     */
    val isConfigured: Boolean
        get() = apiId > 0 && apiHash.length == 32 && apiHash.all { it.isDigit() || it in 'a'..'f' || it in 'A'..'F' }

    /**
     * Build the key bundle for opening a session, or null when not configured.
     *
     * [sealKey] must be the 32-byte key from the Android Keystore
     * ([KeystoreKeys]); it seals the session at rest and is never derived from
     * the API credentials.
     */
    fun sessionKeys(sealKey: ByteArray): SessionKeys? {
        if (!isConfigured) return null
        if (sealKey.size != 32) return null
        return SessionKeys(apiId = apiId, apiHash = apiHash, sealKey = sealKey)
    }

    /**
     * One sentence for the UI. Never includes any part of the credential.
     */
    fun missingReason(): String =
        "Telegram API credentials are not configured in this build, so sign-in " +
            "cannot contact Telegram. See docs/SIGNING_SETUP.md."
}
