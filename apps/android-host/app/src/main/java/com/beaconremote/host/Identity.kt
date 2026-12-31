package com.beaconremote.host

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Base64
import com.google.crypto.tink.subtle.Ed25519Sign
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/**
 * This phone's identity: an Ed25519 key pair whose private half never leaves the device unprotected.
 * The 32-byte seed is sealed with an Android Keystore AES key (hardware backed where available) and
 * stored next to the pairing details. Presence and policy requests are signed with it, exactly like the
 * Windows host (docs/protocol.md).
 */
class Identity(private val context: Context) {
    private val prefs = context.getSharedPreferences("identity", Context.MODE_PRIVATE)

    var server: String
        get() = prefs.getString("server", "") ?: ""
        private set(value) = prefs.edit().putString("server", value).apply()
    var machineId: String
        get() = prefs.getString("machineId", "") ?: ""
        private set(value) = prefs.edit().putString("machineId", value).apply()
    var name: String
        get() = prefs.getString("name", "") ?: ""
        private set(value) = prefs.edit().putString("name", value).apply()

    /** Whether the person wants this phone reachable; kept across restarts, cleared by Stop being available. */
    var wantsAvailable: Boolean
        get() = prefs.getBoolean("available", false)
        set(value) = prefs.edit().putBoolean("available", value).apply { if (value) remove("removed") }.apply()

    /** The server no longer accepts this phone: only pairing it again helps. Going online asks once more. */
    var removed: Boolean
        get() = prefs.getBoolean("removed", false)
        set(value) = prefs.edit().putBoolean("removed", value).apply()

    /** Clipboard sharing with a viewer: "off", "button" (only when the viewer presses a button, the default) or "auto". */
    var clipboardMode: String
        get() = prefs.getString("clipboardMode", "button").takeIf { it in CLIPBOARD_MODES } ?: "button"
        set(value) { if (value in CLIPBOARD_MODES) prefs.edit().putString("clipboardMode", value).apply() }

    /** Whether an attended screen share also sends the phone's playback sound. Off by default; never the microphone. */
    // The phone's own sound is part of sharing the screen: always on, no setting (the microphone stays its own switch).
    var shareSound: Boolean
        get() = true
        set(@Suppress("UNUSED_PARAMETER") value) {}

    /**
     * Whether an unattended viewer may keep working while the phone is locked, so its person can type the passcode in
     * the viewer. The passcode is typed by the person each time and is never stored or logged.
     */
    // Unlocking from a viewer is part of connecting without asking (no separate switch): on exactly while that is on.
    // Each session also has to be one that connected without asking (ViewerUnlock.allowed).
    var unlockFromViewer: Boolean
        get() = unattended
        set(@Suppress("UNUSED_PARAMETER") value) {}

    /** Whether a trusted viewer may hear this phone's microphone (ADR 0057). Off in a fresh install. */
    var shareMic: Boolean
        get() = prefs.getBoolean("shareMic", false)
        set(value) = prefs.edit().putBoolean("shareMic", value).apply()

    /** Android's question about sound came up by itself once; after that only when the person taps something that needs it. */
    var soundAsked: Boolean
        get() = prefs.getBoolean("soundAsked", false)
        set(value) = prefs.edit().putBoolean("soundAsked", value).apply()

    /** Chosen on the pairing screen: turn on "connect without asking" automatically once setup finishes. */
    var unattendedAfterSetup: Boolean
        get() = prefs.getBoolean("unattendedAfterSetup", false)
        set(value) = prefs.edit().putBoolean("unattendedAfterSetup", value).apply()

    /** The owner lets a trusted viewer talk through this phone's speaker (ADR 0058). Off in a fresh install. */
    var talkIn: Boolean
        get() = prefs.getBoolean("talkIn", false)
        set(value) = prefs.edit().putBoolean("talkIn", value).apply()

    /** Files may come straight from the owner's other devices (ADR 0119). Off in a fresh install. */
    var copies: Boolean
        get() = prefs.getBoolean("copies", false)
        set(value) = prefs.edit().putBoolean("copies", value).apply()

    /** The pairing and push address the server last accepted (ADR 0091), so it is told only of a change. */
    var pushAddress: String
        get() = prefs.getString("pushAddress", "") ?: ""
        set(value) = prefs.edit().putString("pushAddress", value).apply()

    val paired: Boolean get() = machineId.isNotEmpty() && prefs.contains("seed")
    /** Raised only by the local setup screen. Server policy alone cannot enable capture. */
    var unattended: Boolean
        get() = prefs.getBoolean("unattended", false)
        set(value) {
            AccessIntents.fence.invalidate { check(prefs.edit().putBoolean("unattended", value).commit()) }
            if (!value) prefs.edit().remove("browsers").apply()
        }

    /** The owner's browsers that somebody allowed on this phone (ADR 0112). Only these connect without asking. */
    private val browsers: List<String>
        get() = (prefs.getString("browsers", "") ?: "").split(',').filter(PeerProof::validKey)
    fun knowsBrowser(key: String): Boolean = PeerProof.validKey(key) && key in browsers
    fun rememberBrowser(key: String) {
        if (PeerProof.validKey(key)) {
            prefs.edit().putString("browsers", (browsers - key + key).takeLast(MOST_BROWSERS).joinToString(",")).apply()
        }
    }

    fun accessBinding() = AccessBinding(server, machineId)
    fun applyAccessIntent(ticket: AccessIntentFence.Ticket, enabled: Boolean): Boolean =
        AccessIntents.fence.apply(ticket, accessBinding()) {
            check(paired)
            if (!enabled) prefs.edit().remove("browsers").apply()
            if (!prefs.edit().putBoolean("unattended", enabled).commit()) {
                prefs.edit().putBoolean("unattended", false).commit()
                error("Could not save the local access setting")
            }
        }

    /** A new key pair for pairing. The seed is stored only once the server accepts the enrollment. */
    fun newKey(): Pair<ByteArray, String> {
        val pair = Ed25519Sign.KeyPair.newKeyPair()
        return pair.privateKey to Base64.encodeToString(pair.publicKey, Base64.NO_WRAP)
    }

    fun savePairing(server: String, machineId: String, name: String, seed: ByteArray) {
        prefs.edit().putString("seed", seal(seed)).remove("browsers").apply()
        this.server = server
        this.machineId = machineId
        this.name = name
    }

    fun clear() {
        AccessIntents.fence.invalidate { prefs.edit().clear().apply() }
        runCatching { KeyStore.getInstance("AndroidKeyStore").apply { load(null) }.deleteEntry(ALIAS) }
    }

    /** What others know this phone by. */
    fun publicKey(): String =
        PeerProof.url(Ed25519Sign.KeyPair.newKeyPairFromSeed(unseal(prefs.getString("seed", null) ?: error("Not paired"))).publicKey)

    /** The raw Ed25519 signature of these exact bytes. */
    fun signBytes(message: ByteArray): ByteArray {
        val seed = unseal(prefs.getString("seed", null) ?: error("Not paired"))
        return Ed25519Sign(seed).sign(message)
    }

    /** Base64 Ed25519 signature of the exact canonical message. */
    fun sign(message: String): String {
        val seed = unseal(prefs.getString("seed", null) ?: error("Not paired"))
        return Base64.encodeToString(Ed25519Sign(seed).sign(message.toByteArray(Charsets.UTF_8)), Base64.NO_WRAP)
    }

    private fun key(): SecretKey {
        val store = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
        (store.getKey(ALIAS, null) as? SecretKey)?.let { return it }
        val generator = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore")
        generator.init(
            KeyGenParameterSpec.Builder(ALIAS, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .setKeySize(256)
                .build(),
        )
        return generator.generateKey()
    }

    private fun seal(seed: ByteArray): String {
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.ENCRYPT_MODE, key())
        val sealed = cipher.doFinal(seed)
        return Base64.encodeToString(cipher.iv + sealed, Base64.NO_WRAP)
    }

    private fun unseal(stored: String): ByteArray {
        val bytes = Base64.decode(stored, Base64.NO_WRAP)
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.DECRYPT_MODE, key(), GCMParameterSpec(128, bytes, 0, 12))
        return cipher.doFinal(bytes, 12, bytes.size - 12)
    }

    companion object {
        private const val ALIAS = "beacon-remote-host-identity"
        private const val MOST_BROWSERS = 32
        val CLIPBOARD_MODES = listOf("off", "button", "auto")
    }
}
