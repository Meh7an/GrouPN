package tech.mehran.groupn.vpn

import uniffi.mobile_core.Connection
import uniffi.mobile_core.HubRecord
import uniffi.mobile_core.Status

/** What a change of network, or of the networks chosen, asks of the VPN. */
enum class NetworkStep { HOLD, RETURN, STAY }

/** The VPN service's decisions about its hubs, apart from Android so that they can be tested. */
object HubRun {
    /**
     * "Use GrouPN on" covers every hub: they go off on a network not chosen and come back on a
     * chosen one. `waits` is whether the user left any on, and `held` whether they are off for it.
     */
    fun step(now: NetworkNow, choice: NetworkChoice, waits: Boolean, held: Boolean): NetworkStep {
        if (!waits || now == NetworkNow.None) return NetworkStep.STAY
        val allowed = choice.allows(now)
        return when {
            !allowed && !held -> NetworkStep.HOLD
            allowed && held -> NetworkStep.RETURN
            else -> NetworkStep.STAY
        }
    }

    /**
     * Whether a start by Android (always-on, or a killed service again) leaves the selected hub
     * off: the user turned it off and left another on. With none left on it connects, as
     * always-on asks.
     */
    fun startsOthersOnly(wanted: Boolean, othersOn: Boolean): Boolean = !wanted && othersOn

    /** Whether a hub beside the selected one runs, or would but for its overlay. */
    fun othersRun(status: Status?): Boolean = status?.hubs.orEmpty().any { !it.selected && runs(it) }

    private fun runs(hub: HubRecord): Boolean = hub.connection !is Connection.Off || hub.refused != null

    /** Off still keeps a narrow VPN for always rules and kept services. */
    fun narrow(status: Status?): Boolean = status != null && (status.alwaysRules > 0u || status.servicesKept > 0u)
}
