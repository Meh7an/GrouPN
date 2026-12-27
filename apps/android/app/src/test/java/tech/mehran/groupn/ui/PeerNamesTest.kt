package tech.mehran.groupn.ui

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test
import tech.mehran.groupn.Strings
import tech.mehran.groupn.core.NetworkGateway
import tech.mehran.groupn.ui.SomeHubs.three
import uniffi.mobile_core.CoreException
import uniffi.mobile_core.DeviceAddressRecord
import uniffi.mobile_core.DeviceListRecord
import uniffi.mobile_core.DeviceRecord
import uniffi.mobile_core.HubListState
import uniffi.mobile_core.ListedHubRecord
import uniffi.mobile_core.NameSupport
import uniffi.mobile_core.PeerKind
import uniffi.mobile_core.PeerNameList
import uniffi.mobile_core.PeerNameRecord

/** The names of the devices on home, the selected hub, and office, with the desktop apps' texts. */
class PeerNamesTest {
    private fun place(hub: String, name: String, host: Int): DeviceAddressRecord {
        val net = if (hub == "home") 0 else 1
        return DeviceAddressRecord("id-$hub", name, "10.201.$net.$host", true, null, emptyList())
    }

    private fun device(vararg places: DeviceAddressRecord) = DeviceRecord(places[0].name, PeerKind.COMPUTER, true, null, places.toList())

    private val build = device(place("office", "build-01", 15))
    private val homeDesk = device(place("home", "desk-01", 22))
    private val officeDesk = device(place("office", "desk-01", 22))
    private val nas = device(place("home", "nas-04", 24), place("office", "nas-04", 40))
    private val phone = device(place("home", "phone-05", 26), place("office", "work-phone", 42))
    private val devices = listOf(build, homeDesk, officeDesk, nas, phone)
    private val list = DeviceListRecord(
        listOf(ListedHubRecord("id-home", "home", HubListState.CURRENT), ListedHubRecord("id-office", "office", HubListState.CURRENT)),
        devices,
    )

    /** `name` of the peer `peer` on `hub`, which is the peer's own unless told apart. */
    private fun entry(hub: String, peer: String, name: String = peer, short: Boolean = true, active: Boolean = true) =
        PeerNameRecord(name, peer, "id-$hub", hub, "$name.$hub.groupn.internal", active, short)

    private val eight = listOf("cache", "docs", "mail", "media", "music", "photos", "print", "wiki")
    private val entries = listOf(entry("home", "phone-04"), entry("home", "desk-01")) +
        eight.map { entry("home", "desk-01", it) } +
        listOf(
            entry("home", "nas-04"),
            entry("home", "nas-04", "bank"),
            entry("home", "nas-04", "files"),
            entry("home", "phone-05"),
            entry("office", "build-01"),
            entry("office", "desk-01", short = false),
            entry("office", "desk-01", "workshop"),
            entry("office", "nas-04"),
            entry("office", "work-phone"),
        )

    private fun names(
        entries: List<PeerNameRecord> = this.entries,
        support: NameSupport = NameSupport.SHORT,
        hasDnsProvider: Boolean = false,
    ) = PeerNames(PeerNameList(support, "groupn.internal", entries), hasDnsProvider)

    private fun shown(names: PeerNames, device: DeviceRecord) = names.page(device) as DeviceNames.Shown

    /** The lines of the rows a search leaves. */
    private fun also(names: PeerNames, query: String = "") =
        Devices.visible(list, query, names).mapNotNull { device -> names.also(device, query)?.let { device.name to it } }

    @Test
    fun aRowHasTheNamesSetByHandTwoAtMost() {
        assertEquals(
            listOf("desk-01" to "Also cache, docs, 6 more", "desk-01" to "Also workshop", "nas-04" to "Also bank, files"),
            also(names()),
        )
    }

    @Test
    fun searchFindsAnyNameAndShowsTheMatchFirst() {
        assertEquals(listOf("desk-01" to "Also photos, cache, 6 more"), also(names(), " Photos "))
        assertEquals(listOf("desk-01" to "Also workshop", "phone-05" to "Also work-phone"), also(names(), "work"))
        assertEquals(listOf("nas-04" to "Also bank, files"), also(names(), "nas"))
        assertEquals("without names, only its own is found", emptyList<DeviceRecord>(), Devices.visible(list, "photos"))
    }

    @Test
    fun aPeersPageHasEachNameOnceWithWhatItIs() {
        val page = shown(names(), nas)

        assertEquals("Use them wherever you would type the address. They lead to 10.201.0.24.", page.intro)
        assertEquals(
            listOf(PeerNameRow("nas-04", "Its own name"), PeerNameRow("bank", "Set by hand"), PeerNameRow("files", "Set by hand")),
            page.rows,
        )
        assertEquals(
            listOf(PeerNameRow("phone-05", "Its name on home"), PeerNameRow("work-phone", "Its name on office")),
            shown(names(), phone).rows,
        )
        assertEquals(page, Devices.page(three(), list, nas, names()).names)
    }

    @Test
    fun aShortNameThatLeadsElsewhereShowsInFullWithTheReason() {
        val page = shown(names(), officeDesk)

        assertEquals("Use them wherever you would type the address.", page.intro)
        assertEquals(
            listOf(
                PeerNameRow("desk-01.office.groupn.internal", "Its full name. The short one leads to desk-01 on home"),
                PeerNameRow("workshop", "Set by hand"),
            ),
            page.rows,
        )

        val taken = entries.map { if (it.peer == "build-01") it.copy(short = false) else it } + entry("home", "nas-04", "build-01")
        assertEquals(
            listOf(PeerNameRow("build-01.office.groupn.internal", "Its full name. The short one leads to another device on home")),
            shown(names(taken), build).rows,
        )
    }

    @Test
    fun severalAddressesAreNotPromisedWhereAFullNameShows() {
        val taken = entries.map { if (it.hub == "id-office" && it.name == "work-phone") it.copy(short = false) else it }

        assertEquals("Use them wherever you would type the address.", shown(names(taken), phone).intro)
    }

    @Test
    fun fullNamesOnlyShowWithTheEnding() {
        val page = shown(names(support = NameSupport.FULL_ONLY), nas)

        assertEquals(listOf("nas-04.groupn.internal", "bank.groupn.internal", "files.groupn.internal"), page.rows.map { it.name })
    }

    @Test
    fun whereNoNameWorksThePageSaysSoAndNothingElseShows() {
        listOf(names(hasDnsProvider = true), names(support = NameSupport.UNSUPPORTED)).forEach { none ->
            assertEquals(DeviceNames.Unsupported, none.page(nas))
            assertEquals(emptyList<Pair<String, String>>(), also(none))
            assertEquals(emptyList<DeviceRecord>(), Devices.visible(list, "photos", none))
        }
    }

    @Test
    fun nothingShowsBeforeTheNamesWereRead() {
        listOf(PeerNames.UNREAD, PeerNames(null, hasDnsProvider = true)).forEach { unread ->
            assertEquals(DeviceNames.None, unread.page(nas))
            assertNull(unread.also(nas, ""))
        }
    }

    @Test
    fun aNameThatDoesNotAnswerNowIsLeftOut() {
        val office = names(entries.map { it.copy(active = it.hub == "id-office") })

        assertEquals("bank and files are home's", listOf(PeerNameRow("nas-04", "Its own name")), shown(office, nas).rows)
        assertEquals(DeviceNames.None, office.page(homeDesk))
    }

    private class Gateway(private val names: PeerNameList) : NetworkGateway by FeaturesTest.FakeNetwork() {
        var fails = false

        override fun peerNames(): PeerNameList = if (fails) throw CoreException.Failed("shut down") else names
    }

    @Test
    fun theNamesAreReadWithTheDevicesAndStayWhenAReadFails() {
        val known = PeerNameList(NameSupport.SHORT, "groupn.internal", entries)
        val gateway = Gateway(known)
        val model = NetworkModel(gateway) { it() }
        assertNull(model.names.value)

        model.refreshDevices()
        assertEquals(known, model.names.value)

        gateway.fails = true
        model.refreshNames()
        assertEquals(known, model.names.value)
    }

    @Test
    fun aScreenReaderTakesTheOtherNamesAfterTheDevicesOwn() {
        val names = names()
        val lines = listOf("nas-04", names.also(nas, "")!!, Devices.addressLine(list, nas)!!)

        assertEquals("nas-04, Also bank, files, 10.201.0.24 on home, 10.201.1.40 on office", Strings.spoken(lines))
    }
}
