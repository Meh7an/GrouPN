package tech.mehran.groupn.ui

import tech.mehran.groupn.Strings
import uniffi.mobile_core.Connection
import uniffi.mobile_core.ExitRoute
import uniffi.mobile_core.Profile
import uniffi.mobile_core.RouteState
import uniffi.mobile_core.Selection
import uniffi.mobile_core.Status

/** The hero's look: one per state on the canvas's Status board. */
enum class HeroKind { CONNECTED, CONNECTING, OFF, OFF_RULES, DOWN }

/** How a route line is drawn: through the tunnel (teal), direct, waiting, unreachable or bypassed. */
enum class LineStyle { THROUGH, DIRECT, PENDING, UNREACHABLE, BYPASSED }

data class RouteLine(val label: String, val style: LineStyle)

/** The Status tab's Hubs row: "2 of 3 connected" and "office can't be reached". */
data class HubsSummary(val count: String, val problem: String?)

/**
 * What the Status screen and the notification say about a status: the selected hub's, naming the
 * hubs only on a phone with several.
 */
data class StatusText(
    val kind: HeroKind,
    val title: String,
    val subtitle: String,
    val button: String,
    val routes: List<RouteLine>,
    val rulesLine: String,
    /** The profile buttons' accessible name. */
    val profileLabel: String,
    val addressLabel: String,
    /** Null with one hub. */
    val hubs: HubsSummary?,
) {
    /** Whether the hero's button disconnects (or cancels) rather than connects. */
    val stops: Boolean get() = kind == HeroKind.CONNECTED || kind == HeroKind.CONNECTING || kind == HeroKind.DOWN

    val routesLabel: String get() = Strings.routesNow(routes.map { it.label })

    private class Hero(val kind: HeroKind, val title: String, val subtitle: String, val button: String, val routes: List<RouteLine>)

    companion object {
        /** `time` turns Unix seconds into the phone's clock time, such as 09:14. */
        fun of(status: Status, time: (Long) -> String): StatusText {
            val hub = Hubs.selectedName(status)
            val hero = hero(status, hub, time)
            val isOff = hero.kind == HeroKind.OFF || hero.kind == HeroKind.OFF_RULES
            return StatusText(
                hero.kind,
                hero.title,
                hero.subtitle,
                hero.button,
                hero.routes,
                rulesLine(status.alwaysRules.toInt(), status.neverRules.toInt()),
                profileLabel = when {
                    hub == null -> Strings.CONNECT_WITH
                    isOff -> Strings.connectHubWith(hub)
                    else -> Strings.PROFILE
                },
                addressLabel = hub?.let(Strings::myAddressOn) ?: Strings.MY_ADDRESS,
                hubs = hub?.let { summary(status) },
            )
        }

        private fun hero(status: Status, hub: String?, time: (Long) -> String): Hero =
            when (val connection = status.connection) {
                is Connection.Connected -> Hero(
                    HeroKind.CONNECTED,
                    hub?.let(Strings::connectedTo) ?: Strings.CONNECTED,
                    Strings.profileSince(profileName(connection.selection.profile), time(connection.since)),
                    Strings.DISCONNECT,
                    connectedLines(status, hub, connection.selection),
                )
                is Connection.Connecting -> Hero(
                    HeroKind.CONNECTING,
                    Strings.CONNECTING,
                    Strings.profileOnly(profileName(connection.selection.profile)),
                    Strings.CANCEL,
                    listOf(RouteLine(Strings.STARTING_TUNNEL, LineStyle.PENDING)) + hub?.let { lanLines(status, it, null) }.orEmpty(),
                )
                is Connection.Reconnecting -> Hero(
                    HeroKind.CONNECTING,
                    Strings.RECONNECTING,
                    Strings.profileOnly(profileName(connection.selection.profile)),
                    Strings.CANCEL,
                    connectedLines(status, hub, connection.selection),
                )
                is Connection.Down -> Hero(
                    HeroKind.DOWN,
                    Strings.VPN_DOWN,
                    Strings.profileOnly(profileName(connection.selection.profile)),
                    Strings.DISCONNECT,
                    connectedLines(status, hub, connection.selection),
                )
                Connection.Off -> offHero(status, hub)
            }

        private fun offHero(status: Status, hub: String?): Hero {
            val always = status.alwaysRules.toInt()
            val kept = status.servicesKept.toInt()
            val hasRules = always > 0 || kept > 0
            val connected = Hubs.others(status, HubState.CONNECTED)
            val exit = exitName(status.selection?.exit ?: ExitRoute.REALITY)
            val lines = buildList {
                hub?.let { addAll(lanLines(status, it, null)) }
                if (always > 0) add(RouteLine("${Strings.alwaysRules(always)} · through $exit", LineStyle.THROUGH))
                if (kept > 0) add(RouteLine("${Strings.keptServices(kept)} · through the VPN", LineStyle.THROUGH))
                val rest = if (hasRules || connected.isNotEmpty()) Strings.EVERYTHING_ELSE_DIRECT else Strings.EVERYTHING_DIRECT
                add(RouteLine(rest, LineStyle.DIRECT))
            }
            return Hero(
                if (hasRules) HeroKind.OFF_RULES else HeroKind.OFF,
                when {
                    hub != null -> Strings.hubIsOff(hub)
                    hasRules -> Strings.offWithRules(always + kept)
                    else -> Strings.OFF
                },
                when {
                    connected.isNotEmpty() -> Strings.hubsStayConnected(connected)
                    hasRules -> Strings.ALWAYS_STILL_USE
                    else -> Strings.NOTHING_THROUGH
                },
                Strings.CONNECT,
                lines,
            )
        }

        private fun connectedLines(status: Status, hub: String?, selection: Selection): List<RouteLine> {
            val exit = exitName(selection.exit)
            val always = status.alwaysRules.toInt()
            val never = status.neverRules.toInt()
            val routes = status.routes
            return buildList {
                if (hub == null) {
                    routes.lan?.let { add(line("LAN", it, "through the VPN")) }
                    routes.internet?.let { add(line("Internet", it, "through $exit")) }
                } else {
                    addAll(lanLines(status, hub, routes.lan))
                    routes.internet?.let { add(line("Internet", it, "$hub, through $exit")) }
                }
                if (always > 0) routes.always?.let { add(line(Strings.alwaysRules(always), it, "through $exit")) }
                if (never > 0) routes.never?.let { add(line(Strings.neverRules(never), it, "through $exit")) }
            }
        }

        /**
         * The LAN lines with several hubs: one for the LANs that get through, `selected` being
         * that of the selected `hub`, then one for each that waits or can't be reached.
         */
        private fun lanLines(status: Status, hub: String, selected: RouteState?): List<RouteLine> {
            val connected = Hubs.others(status, HubState.CONNECTED)
            val through = if (selected == RouteState.THROUGH) listOf(hub) + connected else connected
            val waiting = Hubs.others(status, HubState.CONNECTING) + Hubs.others(status, HubState.RECONNECTING)
            return buildList {
                if (through.isNotEmpty()) add(RouteLine("LAN · ${Strings.joinNames(through)}", LineStyle.THROUGH))
                if (selected != null && selected != RouteState.THROUGH) add(line("LAN · $hub", selected, "", ", "))
                waiting.forEach { add(line("LAN · $it", RouteState.WAITING, "", ", ")) }
                Hubs.others(status, HubState.UNREACHABLE).forEach {
                    add(RouteLine("LAN · ${Strings.hubUnreachable(it)}", LineStyle.UNREACHABLE))
                }
            }
        }

        private fun summary(status: Status): HubsSummary {
            val unreachable = Hubs.others(status, HubState.UNREACHABLE)
            return HubsSummary(
                Strings.hubsConnected(Hubs.connectedCount(status.hubs), status.hubs.size),
                if (unreachable.isEmpty()) null else Strings.hubUnreachable(Strings.joinNames(unreachable)),
            )
        }

        private fun line(what: String, state: RouteState, through: String, separator: String = " · "): RouteLine = when (state) {
            RouteState.THROUGH -> RouteLine("$what$separator$through", LineStyle.THROUGH)
            RouteState.DIRECT -> RouteLine("$what${separator}direct", LineStyle.DIRECT)
            RouteState.WAITING -> RouteLine("$what${separator}waiting for the tunnel", LineStyle.PENDING)
            RouteState.UNREACHABLE -> RouteLine("$what${separator}unreachable until it is back", LineStyle.UNREACHABLE)
            RouteState.BYPASSED -> RouteLine("$what${separator}direct for now", LineStyle.BYPASSED)
        }

        private fun rulesLine(always: Int, never: Int): String = when {
            always == 0 && never == 0 -> Strings.NO_RULES
            never == 0 -> "${Strings.alwaysRules(always)} via VPN"
            always == 0 -> "${Strings.neverRules(never)} direct"
            else -> "${Strings.alwaysRules(always)} via VPN, ${Strings.neverRules(never)} direct"
        }

        fun profileName(profile: Profile): String = when (profile) {
            Profile.LAN -> "LAN"
            Profile.INTERNET -> "Internet"
            Profile.FULL -> "Full"
        }

        fun exitName(exit: ExitRoute): String = when (exit) {
            ExitRoute.REALITY -> "REALITY"
            ExitRoute.CDN -> "CDN"
        }
    }
}
