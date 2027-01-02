package com.beaconremote.host

/** Where the phone's Back goes on the main screen: one step back inside the app before it leaves the app. */
object HostNav {
    enum class Back { DEVICE_TAB, CANCEL_CODE, LEAVE }

    fun back(paired: Boolean, page: String, codeShowing: Boolean): Back = when {
        !paired && codeShowing -> Back.CANCEL_CODE
        paired && page != "device" -> Back.DEVICE_TAB
        else -> Back.LEAVE
    }
}

/**
 * Android's permission question after two refusals: it answers "no" at once without asking, so a button that asks again
 * would do nothing. Then only the app's settings page can change it.
 */
object PermissionFallback {
    /**
     * @param allowed the answer
     * @param answered Android gave an answer at all (a dismissed question gives none)
     * @param refusedBefore Android said, before asking, that the person had already refused once
     * @param explainNow Android says, after the answer, that it would still ask next time
     */
    fun openSettings(allowed: Boolean, answered: Boolean, refusedBefore: Boolean, explainNow: Boolean): Boolean =
        !allowed && answered && !refusedBefore && !explainNow
}
