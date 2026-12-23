package tech.mehran.groupn.ui

import uniffi.mobile_core.Connection
import uniffi.mobile_core.ExitRoute
import uniffi.mobile_core.HubRecord
import uniffi.mobile_core.Profile
import uniffi.mobile_core.ReconnectCause
import uniffi.mobile_core.Selection
import uniffi.mobile_core.Status

/** Hubs for the tests: home is selected, office and lab are beside it. */
object SomeHubs {
    val FULL = Selection(Profile.FULL, ExitRoute.REALITY)
    private val LAN = Selection(Profile.LAN, ExitRoute.REALITY)
    private const val SINCE = 1_800_000_000L

    val ON = Connection.Connected(FULL, SINCE)
    val STARTING = Connection.Connecting(LAN)
    val AGAIN = Connection.Reconnecting(LAN, SINCE, ReconnectCause.NETWORK)
    val DOWN = Connection.Down(LAN, SINCE)

    /** The hub of slot `slot`, whose id is `id-<name>` and network 10.201.<slot>.0/24. */
    fun hub(name: String, slot: Int, connection: Connection = Connection.Off, selected: Boolean = false) = HubRecord(
        id = "id-$name",
        name = name,
        overlay = "10.201.$slot.0/24",
        address = "10.201.$slot.31",
        slot = slot.toUByte(),
        selected = selected,
        connection = connection,
        refused = null,
        exitUp = null,
    )

    /** The status with `hubs`, whose selected one gives the connection. */
    fun status(vararg hubs: HubRecord): Status = AppModelTest.status(FULL).copy(
        connection = hubs.first { it.selected }.connection,
        hubs = hubs.sortedByDescending { it.selected },
        maxHubs = 8u,
    )

    fun three(home: Connection = ON, office: Connection = ON, lab: Connection = Connection.Off): Status =
        status(hub("home", 0, home, selected = true), hub("office", 1, office), hub("lab", 2, lab))
}
