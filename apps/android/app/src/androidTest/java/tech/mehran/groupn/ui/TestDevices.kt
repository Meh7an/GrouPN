package tech.mehran.groupn.ui

import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.SemanticsMatcher
import uniffi.mobile_core.DeviceAddressRecord
import uniffi.mobile_core.DeviceListRecord
import uniffi.mobile_core.DeviceRecord
import uniffi.mobile_core.HubListState
import uniffi.mobile_core.ListedHubRecord
import uniffi.mobile_core.NameSupport
import uniffi.mobile_core.PeerKind
import uniffi.mobile_core.PeerNameList
import uniffi.mobile_core.PeerNameRecord

/** Devices of [TestHubs]' home and office: nas-04 on both, a desk-01 on each, build-01 on office. */
object TestDevices {
    private fun place(hub: String, name: String, address: String, online: Boolean?) =
        DeviceAddressRecord(hub, name, address, online, null, emptyList())

    private fun device(vararg places: DeviceAddressRecord) =
        DeviceRecord(places[0].name, PeerKind.COMPUTER, places[0].online, null, places.toList())

    fun nas(office: Boolean? = true) =
        device(place("home", "nas-04", "10.201.0.24", true), place("office", "nas-04", "10.201.1.40", office))

    /** The list while office stands as `office`; its peers are unknown unless it answers. */
    fun list(office: HubListState = HubListState.CURRENT): DeviceListRecord {
        val online = if (office == HubListState.CURRENT) true else null
        return DeviceListRecord(
            listOf(ListedHubRecord("home", "home", HubListState.CURRENT), ListedHubRecord("office", "office", office)),
            listOf(
                device(place("office", "build-01", "10.201.1.15", online)),
                device(place("home", "desk-01", "10.201.0.22", true)),
                device(place("office", "desk-01", "10.201.1.22", online)),
                nas(online),
            ),
        )
    }

    private fun name(hub: String, peer: String, name: String = peer, short: Boolean = true) =
        PeerNameRecord(name, peer, hub, hub, "$name.$hub.groupn.internal", active = true, short = short)

    /** The names of [list]: bank and files are nas-04's too, and office's desk-01 has none that is short. */
    fun names(hasDnsProvider: Boolean = false) = PeerNames(
        PeerNameList(
            NameSupport.SHORT,
            "groupn.internal",
            listOf(
                name("home", "desk-01"),
                name("home", "nas-04"),
                name("home", "nas-04", "bank"),
                name("home", "nas-04", "files"),
                name("office", "build-01"),
                name("office", "desk-01", short = false),
                name("office", "nas-04"),
            ),
        ),
        hasDnsProvider,
    )

    /** A node with `text` as one of its lines, whose spaces do not break. */
    fun line(text: String) = SemanticsMatcher("has the line '$text'") { node ->
        node.config.getOrNull(SemanticsProperties.Text).orEmpty().any { it.text.replace(Char(0xA0), ' ') == text }
    }
}
