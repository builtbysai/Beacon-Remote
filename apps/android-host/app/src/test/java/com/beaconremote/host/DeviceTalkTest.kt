package com.beaconremote.host

import com.google.crypto.tink.subtle.Ed25519Sign
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class DeviceTalkTest {
    @Test
    fun twoThatWereCutOffFindEachOtherAgain() {
        // The first time, whoever is there is new.
        assertFalse(DeviceTalk().meets(null, 0))
        assertTrue(DeviceTalk().meets("a", 2))
        // What "a" left behind is not worth another attempt; its next visit is.
        val before = DeviceTalk().apply { of = "a"; heard = 1 }
        val talk = DeviceTalk(before)
        assertNotEquals(before.visit, talk.visit)
        assertFalse(talk.meets("a", 2))
        assertEquals(3, talk.heard)
        assertTrue(talk.meets("b", 0))
        assertFalse(talk.meets(null, 0))
        assertNull(talk.of)
        assertEquals(0, talk.heard)
        // It begins again before it said a word: this side's words still reach it. After that, both begin anew.
        talk.of = "b"
        assertTrue(talk.adopts("c"))
        assertEquals("c", talk.of)
        talk.heard = 1
        assertFalse(talk.adopts("d"))
        assertFalse(talk.adopts(null))
    }

    @Test
    fun onlyTheDeviceInTheOrderBehindThisConnectionIsProven() {
        val (sender, stranger) = List(2) { Ed25519Sign.KeyPair.newKeyPair() }
        val link = "0f8fad5b-d9cb-469f-a165-70867728950e"
        val key = PeerProof.url(sender.publicKey)
        val now = 2_000_000_000_000L
        fun sdp(byte: String) = "v=0\r\na=fingerprint:sha-256 " + List(32) { byte }.joinToString(":") + "\r\n"
        fun shown(by: Ed25519Sign.KeyPair, on: String = link, role: String = "link-from") =
            PeerProof.Session(on, { Ed25519Sign(by.privateKey).sign(it) }, now + 3_600_000).proof(0, sdp("AB"), "nonce", now, role)!!
        fun judged(proof: PeerProof.Proof, sdp: String = sdp("AB"), nonce: String = "nonce", at: Long = now) =
            PeerProof.device(key, link, "link-from", nonce, sdp, proof, at)
        assertEquals(PeerProof.Other.PROVEN, judged(shown(sender)))
        assertEquals(PeerProof.Other.STRANGER, judged(shown(stranger)))
        assertEquals(PeerProof.Other.STRANGER, judged(shown(sender, on = "0f8fad5b-d9cb-469f-a165-70867728950f")))
        // The right device, but not for this connection, this attempt or this side.
        assertEquals(PeerProof.Other.KNOWN, judged(shown(sender), sdp = sdp("CD")))
        assertEquals(PeerProof.Other.KNOWN, judged(shown(sender), nonce = "earlier"))
        assertEquals(PeerProof.Other.KNOWN, judged(shown(sender, role = "link-to")))
        assertEquals(PeerProof.Other.KNOWN, judged(shown(sender, role = "viewer")))
        assertEquals(PeerProof.Other.KNOWN, judged(shown(sender), at = now + 200_000))
        assertEquals(PeerProof.Other.STRANGER, judged(shown(sender), at = now + 4 * 3_600_000L))
    }
}
