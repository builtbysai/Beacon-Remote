package com.beaconremote.host

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class FileBudgetTest {
    @Test
    fun filePiecesNeedPermissionAndAPieceSizeBeforeTheyAreQueued() {
        assertTrue(FileBudget.admits(binary = true, size = 4 + FileReceiver.MAX_CHUNK, permitted = true))
        assertFalse(FileBudget.admits(binary = true, size = 4 + FileReceiver.MAX_CHUNK, permitted = false))
        assertFalse(FileBudget.admits(binary = true, size = 5 + FileReceiver.MAX_CHUNK, permitted = true))
        assertFalse(FileBudget.admits(binary = true, size = 4, permitted = true))
        assertTrue(FileBudget.admits(binary = false, size = 200, permitted = false))
        assertFalse(FileBudget.admits(binary = false, size = 0, permitted = true))
        assertFalse(FileBudget.admits(binary = false, size = FileBudget.MAX_TEXT + 1, permitted = true))
    }

    @Test
    fun whatWaitsForTheFileThreadIsBounded() {
        val budget = FileBudget(mostQueued = 100)
        assertTrue(budget.queue(60))
        assertFalse(budget.queue(41))
        assertTrue(budget.queue(40))
        assertFalse(budget.queue(1))
        budget.dequeued(60)
        assertTrue(budget.queue(60))
        assertFalse(budget.queue(-1))
    }

    @Test
    fun theSessionTotalIsKeptAcrossConnections() {
        val budget = FileBudget(mostSaved = 1000)
        assertTrue(budget.fits(1000))
        budget.saved(700)
        // A reconnect makes a new receiver, but it shares this budget.
        assertTrue(budget.fits(300))
        assertFalse(budget.fits(301))
        assertFalse(budget.fits(-1))
    }

    @Test
    fun aFileMustLeaveRoomFreeOnThePhone() {
        val reserve = FileBudget.FREE_RESERVE
        assertTrue(FileBudget.roomFor(free = reserve + 10, size = 10))
        assertFalse(FileBudget.roomFor(free = reserve + 9, size = 10))
        assertFalse(FileBudget.roomFor(free = 10, size = 10))
        assertTrue(FileBudget.roomFor(free = null, size = 10))
    }
}
