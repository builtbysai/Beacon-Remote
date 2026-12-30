package com.beaconremote.host

import com.google.crypto.tink.subtle.Ed25519Sign
import com.google.crypto.tink.subtle.Ed25519Verify
import java.security.SecureRandom
import java.util.Base64

/**
 * Peer authentication (ADR 0061): proof, sent beside each offer, that it was made by this phone. The phone signs a
 * delegation of a key it mints for the session with its identity key, then signs a statement over the DTLS fingerprint in
 * the offer with that session key. The viewer checks the chain against the key it pinned for this phone. The bytes
 * are the same ones the TypeScript and Rust sides build; the shared vector keeps them identical.
 */
object PeerProof {
    private val encoder = Base64.getUrlEncoder().withoutPadding()
    private val fingerprintLine = Regex("^a=fingerprint:sha-256 ([0-9A-Fa-f:]+)\\s*$")

    /** A statement made for one offer stays good for this long. */
    const val STATEMENT_LIFETIME_MS = 30_000L

    fun url(bytes: ByteArray): String = encoder.encodeToString(bytes)

    /** The DTLS fingerprint in an SDP, normalised; null if there is none or the media sections disagree. */
    fun sdpFingerprint(sdp: String): String? {
        val found = LinkedHashSet<String>()
        for (line in sdp.split("\r\n", "\n")) {
            if (!line.startsWith("a=fingerprint:")) continue
            val match = fingerprintLine.matchEntire(line) ?: return null
            found.add("sha-256 " + match.groupValues[1].uppercase())
        }
        return if (found.size == 1) found.first() else null
    }

    fun delegationText(sessionId: String, sessionKey: String, expiresAtMs: Long): String =
        "beacon-peer-delegation-v1\nsession:$sessionId\nkey:$sessionKey\nexpires:$expiresAtMs"

    fun statementText(
        sessionId: String,
        generation: Long,
        fingerprint: String,
        nonce: String,
        expiresAtMs: Long,
        role: String = "host",
    ): String =
        "beacon-peer-v1\nsession:$sessionId\ngeneration:$generation\nrole:$role\nfingerprint:$fingerprint\nnonce:$nonce\nexpires:$expiresAtMs"

    data class Proof(
        val sessionId: String,
        val sessionKey: String,
        val delegationExpiresAtMs: Long,
        val delegationSignature: String,
        val nonce: String,
        val statementExpiresAtMs: Long,
        val statementSignature: String,
    )

    /**
     * One session's keys: a key minted for this session and the identity key's signature delegating it. The identity key
     * only ever signs the delegation, once; the session key signs every offer.
     */
    class Session(
        private val sessionId: String,
        sign: (ByteArray) -> ByteArray,
        private val expiresAtMs: Long,
        private val seed: ByteArray = Ed25519Sign.KeyPair.newKeyPair().privateKey,
    ) {
        private val publicKey: String =
            url(Ed25519Sign.KeyPair.newKeyPairFromSeed(seed).publicKey)
        private val delegationSignature: String =
            url(sign(delegationText(sessionId, publicKey, expiresAtMs).toByteArray(Charsets.UTF_8)))

        /** The proof for this offer, or null when the SDP has no single fingerprint to vouch for. */
        fun proof(
            generation: Long,
            sdp: String,
            nonce: ByteArray,
            nowMs: Long,
        ): Proof? = proof(generation, sdp, url(nonce), nowMs, "host")

        /** For another device (ADR 0119): over the nonce that one chose. */
        fun proof(
            generation: Long,
            sdp: String,
            nonceText: String,
            nowMs: Long,
            role: String,
        ): Proof? {
            val fingerprint = sdpFingerprint(sdp) ?: return null
            val statementEnd = nowMs + STATEMENT_LIFETIME_MS
            val signature =
                Ed25519Sign(seed).sign(
                    statementText(sessionId, generation, fingerprint, nonceText, statementEnd, role)
                        .toByteArray(Charsets.UTF_8),
                )
            return Proof(
                sessionId,
                publicKey,
                expiresAtMs,
                delegationSignature,
                nonceText,
                statementEnd,
                url(signature),
            )
        }
    }

    /** A browser's public key as the website writes it, and nothing else. */
    fun validKey(key: String): Boolean =
        key.length == 43 && runCatching { Base64.getUrlDecoder().decode(key).size == 32 }.getOrDefault(false)

    /**
     * Whether the browser with this key made exactly this answer to exactly this offer (ADR 0112). The server passes the
     * answer on and could replace it, so nothing else it says about the viewer counts.
     */
    fun viewerProven(
        key: String,
        sessionId: String,
        generation: Long,
        offerNonce: String,
        sdp: String,
        expiresAtMs: Long,
        signature: String,
        nowMs: Long,
    ): Boolean {
        if (!validKey(key) || offerNonce.isEmpty()) return false
        val fingerprint = sdpFingerprint(sdp) ?: return false
        if (expiresAtMs + CLOCK_SKEW_MS <= nowMs || expiresAtMs - nowMs > MAX_STATEMENT_MS + CLOCK_SKEW_MS) return false
        return runCatching {
            Ed25519Verify(Base64.getUrlDecoder().decode(key)).verify(
                Base64.getUrlDecoder().decode(signature),
                statementText(sessionId, generation, fingerprint, offerNonce, expiresAtMs, "viewer")
                    .toByteArray(Charsets.UTF_8),
            )
        }.isSuccess
    }

    enum class Other { PROVEN, KNOWN, STRANGER }

    /**
     * Whether the device with this key, from the owner's own order, is behind exactly this connection (ADR 0119).
     * KNOWN: it is that device, but the proof belongs to something else, such as an earlier attempt.
     */
    fun device(key: String, link: String, role: String, nonce: String, sdp: String, proof: Proof, nowMs: Long): Other {
        fun signed(by: String, text: String, signature: String) = validKey(by) && runCatching {
            Ed25519Verify(Base64.getUrlDecoder().decode(by)).verify(Base64.getUrlDecoder().decode(signature), text.toByteArray(Charsets.UTF_8))
        }.isSuccess
        fun current(until: Long, most: Long) = until in (nowMs - CLOCK_SKEW_MS + 1)..(nowMs + most + CLOCK_SKEW_MS)
        val delegated = current(proof.delegationExpiresAtMs, MAX_DELEGATION_MS) &&
            signed(key, delegationText(link, proof.sessionKey, proof.delegationExpiresAtMs), proof.delegationSignature)
        if (!delegated) return Other.STRANGER
        val fingerprint = sdpFingerprint(sdp) ?: return Other.KNOWN
        val stated = current(proof.statementExpiresAtMs, MAX_STATEMENT_MS) && nonce.isNotEmpty() && signed(
            proof.sessionKey, statementText(link, 0, fingerprint, nonce, proof.statementExpiresAtMs, role), proof.statementSignature,
        )
        return if (stated) Other.PROVEN else Other.KNOWN
    }

    private const val MAX_DELEGATION_MS = 13 * 3_600_000L
    private const val MAX_STATEMENT_MS = 60_000L
    private const val CLOCK_SKEW_MS = 120_000L

    fun newNonce(): ByteArray = ByteArray(16).also { SecureRandom().nextBytes(it) }
}
