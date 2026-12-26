package tech.mehran.groupn.ui

import uniffi.mobile_core.Connection
import uniffi.mobile_core.ExitRoute
import uniffi.mobile_core.HubRecord
import uniffi.mobile_core.Profile
import uniffi.mobile_core.RouteState
import uniffi.mobile_core.Routes
import uniffi.mobile_core.Selection
import uniffi.mobile_core.Status

/** Three hubs for the screens' tests, each with its name as id: home selected, office on, lab off. */
object TestHubs {
    val FULL = Selection(Profile.FULL, ExitRoute.REALITY)
    val ON = Connection.Connected(FULL, 1_800_000_000)

    private fun hub(name: String, slot: Int, connection: Connection, selected: Boolean = false) = HubRecord(
        id = name,
        name = name,
        overlay = "10.201.$slot.0/24",
        address = "10.201.$slot.31",
        slot = slot.toUByte(),
        selected = selected,
        connection = connection,
        refused = null,
        exitUp = null,
    )

    val page = HubsPage(
        listOf(hub("home", 0, ON, selected = true), hub("office", 1, ON), hub("lab", 2, Connection.Off)),
        max = 8,
    )

    /** The status with these hubs. */
    fun status() = Status(
        connection = ON,
        selection = FULL,
        exits = listOf(ExitRoute.REALITY),
        routes = Routes(RouteState.THROUGH, RouteState.THROUGH, null, null),
        alwaysRules = 0u,
        neverRules = 0u,
        servicesKept = 0u,
        address = "10.201.0.31",
        tunnel = null,
        checkedAt = null,
        hubs = page.hubs,
    )

    fun actions(calls: MutableList<String>) = HubsActions(
        back = {},
        openTab = {},
        add = { calls += "add" },
        select = { calls += "select $it" },
        connect = { calls += "connect $it" },
        disconnect = { calls += "disconnect $it" },
        copyAddress = { calls += "copy $it" },
        openRename = { calls += "rename $it" },
        typeName = {},
        saveName = {},
        openRemove = { calls += "remove $it" },
        confirmRemove = {},
        closeDialogs = {},
    )
}
