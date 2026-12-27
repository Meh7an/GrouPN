package tech.mehran.groupn.ui

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import tech.mehran.groupn.core.NetworkGateway
import tech.mehran.groupn.ui.SomeHubs.AGAIN
import tech.mehran.groupn.ui.SomeHubs.DOWN
import tech.mehran.groupn.ui.SomeHubs.ON
import tech.mehran.groupn.ui.SomeHubs.STARTING
import tech.mehran.groupn.ui.SomeHubs.three
import uniffi.mobile_core.Connection
import uniffi.mobile_core.DeviceAddressRecord
import uniffi.mobile_core.DeviceListRecord
import uniffi.mobile_core.DeviceRecord
import uniffi.mobile_core.ExitRoute
import uniffi.mobile_core.HubListState
import uniffi.mobile_core.HubRecord
import uniffi.mobile_core.ListedHubRecord
import uniffi.mobile_core.PeerKind
import uniffi.mobile_core.PeerRecord
import uniffi.mobile_core.Profile
import uniffi.mobile_core.Selection
import uniffi.mobile_core.ServiceList

/** The Peers tab's list of every hub's devices, with home (10.201.0) selected and office (10.201.1) on. */
class DevicesTest {
    private fun hubs(home: HubListState = HubListState.CURRENT, office: HubListState = HubListState.CURRENT) =
        listOf(ListedHubRecord("id-home", "home", home), ListedHubRecord("id-office", "office", office))

    private fun home(name: String, host: Int, online: Boolean? = true, seen: Long? = null) =
        DeviceAddressRecord("id-home", name, "10.201.0.$host", online, seen, emptyList())

    private fun office(name: String, host: Int, online: Boolean? = true) =
        DeviceAddressRecord("id-office", name, "10.201.1.$host", online, null, emptyList())

    private fun device(vararg places: DeviceAddressRecord, kind: PeerKind = PeerKind.COMPUTER) =
        DeviceRecord(places[0].name, kind, places[0].online, places[0].lastSeen, places.toList())

    private val build = device(office("build-01", 15))
    private val homeDesk = device(home("desk-01", 22))
    private val officeDesk = device(office("desk-01", 22))
    private val nas = device(home("nas-04", 24), office("nas-04", 40))
    private val phone = device(home("phone-05", 26), office("work-phone", 42), kind = PeerKind.PHONE)
    private val both = DeviceListRecord(hubs(), listOf(build, homeDesk, officeDesk, nas, phone))

    /** `line` with ordinary spaces. */
    private fun plain(line: String?) = line?.replace(Char(0xA0), ' ')

    @Test
    fun addressesNameTheirHubsOnceTwoHubsListPeers() {
        assertEquals("10.201.0.24 on home · 10.201.1.40 on office", plain(Devices.addressLine(both, nas)))
        assertEquals("5 peers on 2 hubs · 5 online", Devices.countLine(both))
        assertEquals(emptyList<HubNotice>(), Devices.notices(both))

        val alone = DeviceListRecord(hubs(office = HubListState.UNANSWERED), listOf(homeDesk))
        assertNull(Devices.addressLine(alone, homeDesk))
        assertEquals("1 peer on home · 1 online", Devices.countLine(alone))
    }

    @Test
    fun aRowShowsTwoAddressesAndCountsTheRest() {
        val many = device(home("nas-04", 24), office("nas-04", 40), office("nas-04", 41), office("nas-04", 42))

        assertEquals("10.201.0.24 on home · 10.201.1.40 on office · 2 more", plain(Devices.addressLine(both, many)))
    }

    @Test
    fun searchFindsEveryNameAddressAndHub() {
        fun found(query: String) = Devices.visible(both, query)

        assertEquals(listOf(phone), found("WORK"))
        assertEquals(listOf(nas, phone), found("10.201.1.4"))
        assertEquals(listOf(build, officeDesk, nas, phone), found("office"))
        assertEquals(both.devices, found(" "))
        val alone = DeviceListRecord(hubs().take(1), listOf(homeDesk))
        assertEquals("a hub that is not shown is not searched", emptyList<DeviceRecord>(), Devices.visible(alone, "home"))
    }

    @Test
    fun aHubThatIsNotListedAsUsualHasANotice() {
        fun notice(state: HubListState) = Devices.notices(DeviceListRecord(hubs(office = state), emptyList())).singleOrNull()

        assertEquals(
            HubNotice("office can't be reached", "Its peers show as Unknown until it answers.", isWarning = true),
            notice(HubListState.LAST_KNOWN),
        )
        assertEquals(
            HubNotice("office can't be reached", "Its peers show once it answers.", isWarning = true),
            notice(HubListState.UNANSWERED),
        )
        assertEquals(
            HubNotice("office's peers aren't listed", "Your Internet profile doesn't use office's LAN.", isWarning = false),
            notice(HubListState.UNUSED),
        )
        assertNull(notice(HubListState.CONNECTING))
    }

    @Test
    fun aDeviceOnTwoHubsHasAnEntryPerAddress() {
        val status = three().let { it.copy(hubs = it.hubs.map { hub -> if (hub.selected) hub.copy(directPeers = listOf("10.201.0.24")) else hub }) }

        val page = Devices.page(status, both, nas)

        assertEquals(
            listOf(
                AddressEntry("On home", "10.201.0.24", "Online · Local network, encrypted", "Copy 10.201.0.24, On home"),
                AddressEntry("On office", "10.201.1.40", "Online · Through office", "Copy 10.201.1.40, On office"),
            ),
            page.entries,
        )
        assertNull("each address says its own path", page.path)
        assertEquals("home", page.servicesHub)
        assertEquals("On office, as work-phone", Devices.page(status, both, phone).entries[1].label)
    }

    @Test
    fun aDeviceThatIsNotOnTheSelectedHubSaysWhoseServicesShow() {
        val page = Devices.page(three(), both, build)

        assertNull(page.onSelected)
        assertEquals("Services show for the selected hub, home.", page.note)
    }

    @Test
    fun anAddressOnAHubThatDoesNotAnswerSaysSo() {
        val list = DeviceListRecord(hubs(office = HubListState.LAST_KNOWN), listOf(device(home("nas-04", 24), office("nas-04", 40, online = null))))

        val page = Devices.page(three(office = DOWN), list, list.devices.single())

        assertEquals("Unknown · office can't be reached", page.entries[1].state)
        val seen = System.currentTimeMillis() / 1000 - 2 * 3600
        val moved = device(office("nas-04", 40), home("nas-04", 24, online = false, seen = seen))
        assertEquals("Last seen 2 h ago", Devices.page(three(), both, moved).entries[1].state)
    }

    @Test
    fun withOneHubThePageIsAsBefore() {
        val peers = listOf(PeerRecord("nas-04", "10.201.0.24", PeerKind.COMPUTER, true, null, emptyList()))
        val status = three(office = Connection.Off)
        val list = Devices.of(peers, status.hubs.first { it.selected })

        val page = Devices.page(status, list, list.devices.single())

        assertEquals(listOf(AddressEntry("Address", "10.201.0.24", null, "Copy 10.201.0.24")), page.entries)
        assertEquals("Through home", page.path)
        assertNull(page.servicesHub)
        assertEquals("Online · Computer", page.line)
    }

    @Test
    fun aPageStaysOnItsDeviceWhenTheFirstAddressChanges() {
        val keys = Devices.keys(phone)
        val moved = device(office("work-phone", 42), home("phone-05", 26, online = false), kind = PeerKind.PHONE)

        assertEquals(moved, Devices.find(both.copy(devices = listOf(homeDesk, moved)), keys))
        assertEquals("one name on two hubs is two devices", officeDesk, Devices.find(both, Devices.keys(officeDesk)))
        assertNull(Devices.find(both.copy(devices = listOf(homeDesk)), keys))
    }

    /** Answers with `list` for every hub, and with one peer for the selected one. */
    private class Gateway(private val list: DeviceListRecord, var duringRead: () -> Unit = {}) : NetworkGateway by FeaturesTest.FakeNetwork() {
        override fun devices(): DeviceListRecord = list.also { duringRead() }
    }

    @Test
    fun theTabReadsEveryHubOnlyWhileAnotherOneIsOn() {
        val model = NetworkModel(Gateway(both)) { it() }
        fun shown() = (model.devices.value as Loaded.Ready).value

        model.showHubs(three().hubs)
        model.refreshDevices()
        assertEquals(both, shown())

        model.showHubs(three(office = Connection.Off).hubs)
        assertEquals("the list stays until it is read again", both, shown())
        model.refreshDevices()
        assertEquals(listOf("home"), shown().hubs.map { it.name })
        assertEquals(listOf("desk-01", "nas-04"), shown().devices.map { it.name })
    }

    @Test
    fun anAnswerFromBeforeAHubLeftIsDropped() {
        val gateway = Gateway(both)
        val model = NetworkModel(gateway) { it() }
        model.showHubs(three().hubs)
        gateway.duringRead = { model.showHubs(three(office = Connection.Off).hubs) }

        model.refreshDevices()

        assertEquals(Loaded.Loading, model.devices.value)
    }

    @Test
    fun anUnreadListOfTheHubAloneSaysWhyByHowTheHubStands() {
        val internet = Connection.Connected(Selection(Profile.INTERNET, ExitRoute.REALITY), 1_800_000_000)
        fun said(home: Connection) = Devices.unread(three(home, office = Connection.Off))

        listOf(Connection.Off, internet).forEach { assertEquals("Connect in LAN or Full to see your peers.", said(it)) }
        assertNull("still connecting", said(STARTING))
        listOf(ON, AGAIN, DOWN).forEach { assertEquals("home can't be reached. Its peers show once it answers.", said(it)) }
        assertEquals("Connect in LAN or Full to see your peers.", Devices.unread(null))
    }

    @Test
    fun servicesThatCouldNotBeReadSayWhyByHowTheHubStands() {
        val offline = Loaded.Failed("Connect in LAN or Full to reach your server.", offline = true)
        fun shown(home: Connection) = Devices.services(offline, three(home, office = Connection.Off))

        assertEquals(offline, shown(Connection.Off))
        assertEquals(offline, Devices.services(offline, null))
        assertEquals("still connecting", Loaded.Loading, shown(STARTING))
        listOf(ON, AGAIN, DOWN).forEach {
            assertEquals("home can't be reached. Its services show once it answers.", (shown(it) as Loaded.Failed).message)
        }

        val refused = Loaded.Failed("no such service", offline = false)
        val list = Loaded.Ready(ServiceList(emptyList(), null))
        listOf(refused, list, Loaded.Loading).forEach { assertEquals(it, Devices.services(it, three(home = DOWN))) }
    }

    @Test
    fun theNamesAreReadAgainWhenAHubsNameStateOrProfileChanges() {
        val before = three().hubs
        val lan = Connection.Connected(Selection(Profile.LAN, ExitRoute.REALITY), 1_800_000_000)
        fun changed(change: (HubRecord) -> HubRecord) = Hubs.naming(before.map { if (it.name == "home") change(it) else it })

        assertEquals(Hubs.naming(before), changed { it.copy(exitUp = true) })
        listOf<(HubRecord) -> HubRecord>(
            { it.copy(name = "work") },
            { it.copy(address = "10.201.0.32") },
            { it.copy(connection = DOWN) },
            { it.copy(connection = lan) },
        ).forEach { change -> assertTrue(Hubs.naming(before) != changed(change)) }
    }

    @Test
    fun theListIsReadAgainWhenAnyHubChangesAndNotForTheSelectedOneAlone() {
        val standing = { home: Connection, office: Connection -> Hubs.standing(three(home, office).hubs) }

        assertTrue(standing(ON, ON) != standing(ON, DOWN))
        assertTrue(standing(ON, ON) != standing(ON, Connection.Off))
        assertEquals(standing(ON, Connection.Off), standing(DOWN, Connection.Off))
    }
}
