package com.beaconremote.host

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Test

class WakeNeighbourTest {
    @Test
    fun theNetworkNameMatchesWhatAWindowsComputerOnTheSameNetworkComputes() {
        // The same value apps/windows-agent/src/network.rs gives for this network.
        assertEquals("88d51d8d35395a07", WakeNeighbour.lanName("192.168.1.1", "192.168.1.0", 24))
        assertNotEquals(
            WakeNeighbour.lanName("192.168.1.1", "192.168.1.0", 24),
            WakeNeighbour.lanName("192.168.1.1", "192.168.2.0", 24),
        )
    }

    @Test
    fun theNetworkPartFollowsThePrefix() {
        val address = byteArrayOf(192.toByte(), 168.toByte(), 1, 57)
        assertEquals("192.168.1.0", WakeNeighbour.networkOf(address, 24))
        assertEquals("192.168.0.0", WakeNeighbour.networkOf(address, 16))
        assertEquals("192.168.1.57", WakeNeighbour.networkOf(address, 32))
        assertEquals("0.0.0.0", WakeNeighbour.networkOf(address, 0))
    }

    @Test
    fun aMagicPacketIsSixFfThenTheAddressSixteenTimes() {
        val packet = WakeNeighbour.magicPacket("AA:BB:CC:DD:EE:01")!!
        assertEquals(102, packet.size)
        assertArrayEquals(ByteArray(6) { 0xFF.toByte() }, packet.copyOfRange(0, 6))
        val address = byteArrayOf(0xAA.toByte(), 0xBB.toByte(), 0xCC.toByte(), 0xDD.toByte(), 0xEE.toByte(), 0x01)
        for (repeat in 0 until 16) assertArrayEquals(address, packet.copyOfRange(6 + repeat * 6, 12 + repeat * 6))
        for (bad in listOf("aa:bb:cc:dd:ee:01", "AA-BB-CC-DD-EE-01", "AA:BB:CC:DD:EE", "")) assertNull(WakeNeighbour.magicPacket(bad))
    }
}
