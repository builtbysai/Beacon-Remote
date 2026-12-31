package com.beaconremote.host

/**
 * Who may work this phone's lock screen, and what a locked phone still allows (ADR 0055, as amended on 21 November:
 * unlocking is part of "Connect without asking", with no separate switch).
 */
object ViewerUnlock {
    /**
     * A viewer may see and use the lock screen only in a session that connected without asking, and only while the
     * owner's own "Connect without asking" setting is on. A session somebody approved on the phone never may.
     */
    fun allowed(unattendedSession: Boolean, ownerOptIn: Boolean): Boolean = unattendedSession && ownerOptIn

    /**
     * Whether the phone counts as reachable for what a viewer was already allowed: always while it is unlocked, and
     * while it is locked only when unlocking from the viewer is allowed ([allowed], or the owner's setting for
     * connecting without asking at all).
     */
    fun reachable(unlockAllowed: Boolean, keyguardLocked: Boolean, deviceLocked: Boolean): Boolean =
        unlockAllowed || unlocked(keyguardLocked, deviceLocked)

    /**
     * A question for the person holding the phone (a live permission) is asked only past its lock, in every kind of
     * session: whoever holds a locked phone has not shown they are its owner.
     */
    fun mayAskHolder(keyguardLocked: Boolean, deviceLocked: Boolean): Boolean = unlocked(keyguardLocked, deviceLocked)

    private fun unlocked(keyguardLocked: Boolean, deviceLocked: Boolean): Boolean = !keyguardLocked && !deviceLocked
}
