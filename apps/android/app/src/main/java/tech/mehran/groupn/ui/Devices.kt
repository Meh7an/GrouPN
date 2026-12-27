package tech.mehran.groupn.ui

import tech.mehran.groupn.Strings
import uniffi.mobile_core.DeviceAddressRecord
import uniffi.mobile_core.DeviceListRecord
import uniffi.mobile_core.DeviceRecord
import uniffi.mobile_core.HubListState
import uniffi.mobile_core.HubRecord
import uniffi.mobile_core.ListedHubRecord
import uniffi.mobile_core.PeerKind
import uniffi.mobile_core.PeerRecord
import uniffi.mobile_core.ServiceList
import uniffi.mobile_core.Status

/** A device by a hub that lists it and its name there, which that hub gives to no other. */
data class DeviceKey(val hub: String, val name: String)

/** What the Peers tab says about a hub whose peers are not listed as they are now. */
data class HubNotice(
    val title: String,
    val body: String,
    /** The hub does not answer; otherwise its peers are left out on purpose. */
    val isWarning: Boolean,
)

/** One address on a peer's page. */
data class AddressEntry(
    /** "Address" with one hub; "On office", or "On office, as work-phone" under another name there. */
    val label: String,
    val address: String,
    /** "Online · Through office"; null with one hub, where the page has it elsewhere. */
    val state: String?,
    val copyLabel: String,
)

/** What a peer's page shows about it beside its services. */
data class PeerPage(
    val name: String,
    /** "Online · Computer". */
    val line: String,
    val online: Boolean?,
    val entries: List<AddressEntry>,
    /** "Through home" in a row of its own with one hub; null where each address says it. */
    val path: String?,
    val names: DeviceNames,
    /** The device on the selected hub, whose services show; null when it is not there. */
    val onSelected: DeviceAddressRecord?,
    /** The selected hub's name where the page names hubs. */
    val servicesHub: String?,
    /** Why no services can show here. */
    val note: String?,
)

/**
 * The peers of every connected hub as the Peers tab and a peer's page show them. A list with one
 * hub names no hub, so it reads as it did before a phone could join several.
 */
object Devices {
    /** How many of a device's addresses its row shows. */
    private const val ROW_ADDRESSES = 2

    /** The selected hub's own list as a list of devices: what shows while no other hub is on. */
    fun of(peers: List<PeerRecord>, hub: HubRecord?): DeviceListRecord {
        val id = hub?.id.orEmpty()
        return DeviceListRecord(
            hubs = listOfNotNull(hub?.let { ListedHubRecord(it.id, it.name, HubListState.CURRENT) }),
            devices = peers.map { peer ->
                val place = DeviceAddressRecord(id, peer.name, peer.address, peer.online, peer.lastSeen, peer.subnets)
                DeviceRecord(peer.name, peer.kind, peer.online, peer.lastSeen, listOf(place))
            },
        )
    }

    fun keys(device: DeviceRecord): List<DeviceKey> = device.addresses.map { DeviceKey(it.hub, it.name) }

    /** The device the first of `keys` that is still listed stands for. */
    fun find(list: DeviceListRecord, keys: List<DeviceKey>): DeviceRecord? =
        keys.firstNotNullOfOrNull { key -> list.devices.firstOrNull { key in keys(it) } }

    private fun listing(list: DeviceListRecord): List<ListedHubRecord> =
        list.hubs.filter { it.state == HubListState.CURRENT || it.state == HubListState.LAST_KNOWN }

    /** Hub names stand beside addresses once two hubs list peers. */
    fun namesHubs(list: DeviceListRecord): Boolean = listing(list).size > 1

    private fun hubName(list: DeviceListRecord, id: String): String = list.hubs.firstOrNull { it.id == id }?.name.orEmpty()

    /** Whether the phone is still connecting to every hub that could list peers. */
    fun isWaiting(list: DeviceListRecord): Boolean =
        list.hubs.isNotEmpty() && list.hubs.all { it.state == HubListState.CONNECTING }

    /** "7 peers on 2 hubs · 6 online", or "5 peers on home · 4 online"; null while no hub lists peers. */
    fun countLine(list: DeviceListRecord): String? {
        val hubs = listing(list)
        val online = list.devices.count { it.online == true }
        return when (hubs.size) {
            0 -> null
            1 -> Strings.peersOn(list.devices.size, hubs.single().name, online)
            else -> Strings.peersOnHubs(list.devices.size, hubs.size, online)
        }
    }

    /** One notice per hub whose peers are not listed as they are now; one still connecting has none. */
    fun notices(list: DeviceListRecord): List<HubNotice> = list.hubs.mapNotNull { hub ->
        when (hub.state) {
            HubListState.CURRENT, HubListState.CONNECTING -> null
            HubListState.LAST_KNOWN -> HubNotice(Strings.hubUnreachable(hub.name), Strings.HUB_PEERS_UNKNOWN, isWarning = true)
            HubListState.UNANSWERED -> HubNotice(Strings.hubUnreachable(hub.name), Strings.HUB_PEERS_LATER, isWarning = true)
            HubListState.UNUSED -> HubNotice(Strings.hubPeersUnused(hub.name), Strings.hubPeersUnusedBody(hub.name), isWarning = false)
        }
    }

    /**
     * What the tab says when the selected hub's own list could not be read; null while the phone is
     * still connecting, after which it is read again.
     */
    fun unread(status: Status?): String? = unread(status, Strings.PEERS_OFFLINE, Strings::hubPeersLater)

    /** The services as they show: a list that could not be read says why as [unread] does for the peers. */
    fun services(read: Loaded<ServiceList>, status: Status?): Loaded<ServiceList> {
        if (read !is Loaded.Failed || !read.offline) return read
        return unread(status, Strings.OFFLINE, Strings::hubServicesLater)?.let { read.copy(message = it) } ?: Loaded.Loading
    }

    private fun unread(status: Status?, notConnected: String, noAnswer: (hub: String) -> String): String? {
        val hub = status?.hubs?.firstOrNull { it.selected }
        return when {
            hub == null || !Hubs.wantsLan(hub) -> notConnected
            Hubs.state(hub) == HubState.CONNECTING -> null
            else -> noAnswer(hub.name)
        }
    }

    /** The devices with `query` in any name or address, or in a hub's name where hubs are named. */
    fun visible(list: DeviceListRecord, query: String, names: PeerNames = PeerNames.UNREAD): List<DeviceRecord> {
        val text = query.trim()
        if (text.isEmpty()) return list.devices
        val namesHubs = namesHubs(list)
        return list.devices.filter { device ->
            device.name.contains(text, ignoreCase = true) || names.matches(device, text) || device.addresses.any { place ->
                place.name.contains(text, ignoreCase = true) ||
                    place.address.contains(text) ||
                    (namesHubs && hubName(list, place.hub).contains(text, ignoreCase = true))
            }
        }
    }

    /** "10.66.0.24 on home · 10.67.0.24 on office · 2 more"; null where hubs go unnamed. */
    fun addressLine(list: DeviceListRecord, device: DeviceRecord): String? {
        if (!namesHubs(list)) return null
        val shown = device.addresses.take(ROW_ADDRESSES).map { Strings.addressOnHub(it.address, hubName(list, it.hub)) }
        val leftOut = device.addresses.size - shown.size
        return Strings.wrapping(shown + listOfNotNull(Strings.moreAddresses(leftOut).takeIf { leftOut > 0 }))
    }

    fun page(status: Status?, list: DeviceListRecord, device: DeviceRecord, names: PeerNames = PeerNames.UNREAD): PeerPage {
        val namesHubs = namesHubs(list)
        val first = device.addresses.first()
        val selected = status?.hubs?.firstOrNull { it.selected }
        // Without a hub to compare with, the list is the selected one's.
        val onSelected = if (selected == null) first else device.addresses.firstOrNull { it.hub == selected.id }
        return PeerPage(
            name = device.name,
            line = "${presenceFirst(device)} · ${kindName(device.kind)}",
            online = device.online,
            entries = if (namesHubs) {
                device.addresses.map { entry(status, list, device, it) }
            } else {
                listOf(AddressEntry(Strings.ADDRESS, first.address, null, Strings.copyThis(first.address)))
            },
            path = if (namesHubs || first.online == null) null else LocalNetwork.path(status, first),
            names = names.page(device),
            onSelected = onSelected,
            servicesHub = selected?.name?.takeIf { namesHubs },
            note = selected?.name?.takeIf { onSelected == null }?.let(Strings::servicesOfSelected),
        )
    }

    private fun entry(status: Status?, list: DeviceListRecord, device: DeviceRecord, place: DeviceAddressRecord): AddressEntry {
        val hub = hubName(list, place.hub)
        val label = if (place.name == device.name) Strings.addressOn(hub) else Strings.addressOnAs(hub, place.name)
        val reason = when (place.online) {
            true -> LocalNetwork.path(status, place)
            false -> null
            null -> Strings.hubUnreachable(hub)
        }
        return AddressEntry(
            label,
            place.address,
            listOfNotNull(state(place), reason).joinToString(" · "),
            Strings.copyFrom(place.address, label),
        )
    }

    private fun state(place: DeviceAddressRecord): String {
        val seen = place.lastSeen?.takeIf { place.online == false } ?: return presence(place.online, null)
        return Strings.lastSeen(Strings.ago(seen, now()))
    }

    /** "Online", "seen 2 h ago", "Offline", or "Unknown" while no hub that answers says. */
    fun presence(online: Boolean?, lastSeen: Long?): String = when (online) {
        true -> Strings.ONLINE
        false -> lastSeen?.let { Strings.seenAgo(it, now()) } ?: Strings.OFFLINE_PEER
        null -> Strings.UNKNOWN_PEER
    }

    /** [presence] where it starts a line. */
    fun presenceFirst(device: DeviceRecord): String =
        presence(device.online, device.lastSeen).replaceFirstChar(Char::uppercase)

    private fun now() = System.currentTimeMillis() / 1000

    fun kindName(kind: PeerKind): String = when (kind) {
        PeerKind.COMPUTER -> Strings.COMPUTER
        PeerKind.PHONE -> Strings.PHONE
    }
}
