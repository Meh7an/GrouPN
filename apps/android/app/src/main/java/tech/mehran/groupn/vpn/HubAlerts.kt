package tech.mehran.groupn.vpn

import tech.mehran.groupn.Strings
import tech.mehran.groupn.ui.HubState
import tech.mehran.groupn.ui.Hubs
import uniffi.mobile_core.HubRecord

/** What happened to a hub beside the selected one, whose own alerts are the VPN's. */
enum class HubChange {
    DOWN,
    BACK,

    /** Turned off, removed or selected: an alert about it no longer says anything true. */
    GONE,
}

data class HubAlert(val id: String, val name: String, val change: HubChange)

/** Follows the hubs beside the selected one, so that each outage is told once and ended once. */
class HubAlerts {
    /** The hubs told to be down, with the name each had then. */
    private val down = mutableMapOf<String, String>()

    /** What to tell about `hubs` after the ones seen before. */
    fun next(hubs: List<HubRecord>): List<HubAlert> {
        val others = hubs.filterNot { it.selected }
        val gone = down.filterKeys { id -> others.none { it.id == id && Hubs.state(it) != HubState.OFF } }
            .map { (id, name) -> HubAlert(id, name, HubChange.GONE) }
        gone.forEach { down.remove(it.id) }
        return gone + others.mapNotNull { hub ->
            when (Hubs.state(hub)) {
                HubState.UNREACHABLE -> HubAlert(hub.id, hub.name, HubChange.DOWN).takeIf { down.put(hub.id, hub.name) == null }
                HubState.CONNECTED -> down.remove(hub.id)?.let { HubAlert(hub.id, hub.name, HubChange.BACK) }
                HubState.OFF, HubState.CONNECTING, HubState.RECONNECTING -> null
            }
        }
    }

    companion object {
        /**
         * The alert's title and text; `connected` is the selected hub's name while it is
         * connected, and `rules` how many rules name the hub.
         */
        fun text(alert: HubAlert, connected: String?, rules: Int): Pair<String, String> = when (alert.change) {
            HubChange.BACK -> Strings.hubBack(alert.name) to
                if (rules > 0) Strings.rulesUseAgain(alert.name, rules) else Strings.HUB_LAN_BACK
            HubChange.DOWN, HubChange.GONE -> Strings.hubUnreachable(alert.name) to listOfNotNull(
                connected?.let(Strings::hubStaysConnected),
                if (rules > 0) Strings.rulesSkipped(alert.name, rules) else Strings.HUB_KEEPS_TRYING,
            ).joinToString(" ")
        }
    }
}
