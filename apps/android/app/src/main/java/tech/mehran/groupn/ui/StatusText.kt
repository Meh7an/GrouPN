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

/** What the Status screen and the notification say about a status. */
data class StatusText(
    val kind: HeroKind,
    val title: String,
    val subtitle: String,
    val button: String,
    val routes: List<RouteLine>,
    val rulesLine: String,
) {
    /** Whether the hero's button disconnects (or cancels) rather than connects. */
    val stops: Boolean get() = kind == HeroKind.CONNECTED || kind == HeroKind.CONNECTING || kind == HeroKind.DOWN

    val routesLabel: String get() = Strings.routesNow(routes.map { it.label })

    companion object {
        /** `time` turns Unix seconds into the phone's clock time, such as 09:14. */
        fun of(status: Status, time: (Long) -> String): StatusText {
            val always = status.alwaysRules.toInt()
            val never = status.neverRules.toInt()
            val kept = status.servicesKept.toInt()
            val rulesLine = rulesLine(always, never)
            return when (val connection = status.connection) {
                is Connection.Connected -> StatusText(
                    HeroKind.CONNECTED,
                    Strings.CONNECTED,
                    Strings.profileSince(profileName(connection.selection.profile), time(connection.since)),
                    Strings.DISCONNECT,
                    connectedLines(status, connection.selection),
                    rulesLine,
                )
                is Connection.Connecting -> StatusText(
                    HeroKind.CONNECTING,
                    Strings.CONNECTING,
                    Strings.profileOnly(profileName(connection.selection.profile)),
                    Strings.CANCEL,
                    listOf(RouteLine(Strings.STARTING_TUNNEL, LineStyle.PENDING)),
                    rulesLine,
                )
                is Connection.Reconnecting -> StatusText(
                    HeroKind.CONNECTING,
                    Strings.RECONNECTING,
                    Strings.profileOnly(profileName(connection.selection.profile)),
                    Strings.CANCEL,
                    connectedLines(status, connection.selection),
                    rulesLine,
                )
                is Connection.Down -> StatusText(
                    HeroKind.DOWN,
                    Strings.VPN_DOWN,
                    Strings.profileOnly(profileName(connection.selection.profile)),
                    Strings.DISCONNECT,
                    connectedLines(status, connection.selection),
                    rulesLine,
                )
                Connection.Off -> offText(status, always, kept, rulesLine)
            }
        }

        private fun offText(status: Status, always: Int, kept: Int, rulesLine: String): StatusText {
            if (always == 0 && kept == 0) {
                return StatusText(
                    HeroKind.OFF,
                    Strings.OFF,
                    Strings.NOTHING_THROUGH,
                    Strings.CONNECT,
                    listOf(RouteLine(Strings.EVERYTHING_DIRECT, LineStyle.DIRECT)),
                    rulesLine,
                )
            }
            val exit = exitName(status.selection?.exit ?: ExitRoute.REALITY)
            val lines = buildList {
                if (always > 0) add(RouteLine("${Strings.alwaysRules(always)} · through $exit", LineStyle.THROUGH))
                if (kept > 0) add(RouteLine("${Strings.keptServices(kept)} · through the VPN", LineStyle.THROUGH))
                add(RouteLine(Strings.EVERYTHING_ELSE_DIRECT, LineStyle.DIRECT))
            }
            return StatusText(
                HeroKind.OFF_RULES,
                Strings.offWithRules(always + kept),
                Strings.ALWAYS_STILL_USE,
                Strings.CONNECT,
                lines,
                rulesLine,
            )
        }

        private fun connectedLines(status: Status, selection: Selection): List<RouteLine> {
            val exit = exitName(selection.exit)
            val always = status.alwaysRules.toInt()
            val never = status.neverRules.toInt()
            val routes = status.routes
            return buildList {
                routes.lan?.let { add(line("LAN", it, "through the VPN")) }
                routes.internet?.let { add(line("Internet", it, "through $exit")) }
                if (always > 0) routes.always?.let { add(line(Strings.alwaysRules(always), it, "through $exit")) }
                if (never > 0) routes.never?.let { add(line(Strings.neverRules(never), it, "through $exit")) }
            }
        }

        private fun line(what: String, state: RouteState, through: String): RouteLine = when (state) {
            RouteState.THROUGH -> RouteLine("$what · $through", LineStyle.THROUGH)
            RouteState.DIRECT -> RouteLine("$what · direct", LineStyle.DIRECT)
            RouteState.WAITING -> RouteLine("$what · waiting for the tunnel", LineStyle.PENDING)
            RouteState.UNREACHABLE -> RouteLine("$what · unreachable until it is back", LineStyle.UNREACHABLE)
            RouteState.BYPASSED -> RouteLine("$what · direct for now", LineStyle.BYPASSED)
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
