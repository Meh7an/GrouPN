package tech.mehran.groupn.ui

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import tech.mehran.groupn.core.NetworkGateway
import tech.mehran.groupn.vpn.NetworkChoice
import tech.mehran.groupn.vpn.NetworkNow
import tech.mehran.groupn.vpn.NetworkWatch
import uniffi.mobile_core.CoreException
import uniffi.mobile_core.DeviceListRecord
import uniffi.mobile_core.DiagnosticsReport
import uniffi.mobile_core.Level
import uniffi.mobile_core.LocalServiceRecord
import uniffi.mobile_core.NameSupport
import uniffi.mobile_core.PeerKind
import uniffi.mobile_core.PeerNameList
import uniffi.mobile_core.PeerRecord
import uniffi.mobile_core.RuleList
import uniffi.mobile_core.RuleRecord
import uniffi.mobile_core.RulesImport
import uniffi.mobile_core.ServiceList
import uniffi.mobile_core.ServiceProtocol
import uniffi.mobile_core.ServiceReach
import uniffi.mobile_core.ServiceRecord

/** The M4.3 models against a fake core; every call runs at once. */
class FeaturesTest {
    private val now: Background = { it() }

    /** The hub `name` alone, selected and on. */
    private fun selected(name: String) = listOf(SomeHubs.hub(name, 0, SomeHubs.ON, selected = true))

    class FakeNetwork : NetworkGateway {
        var offline = false
        var peers = listOf(peer("nas-04", "10.66.0.24"), peer("desk-01", "10.66.0.22"))
        var services = ServiceList(
            listOf(service("desk-01", "SSH", 22u), service("desk-01", "Remote desktop", 3389u), service("nas-04", "Files", 445u)),
            null,
        )
        val levels = mutableListOf<Pair<String, Level?>>()

        /** The hub each call of [levels] was for. */
        val levelHubs = mutableListOf<String?>()
        var local = listOf<LocalServiceRecord>()
        var rules = listOf<RuleRecord>()
        var taken: String? = null
        var moved: UInt? = null

        override fun peers(): List<PeerRecord> {
            if (offline) throw CoreException.Offline("not connected")
            return peers
        }

        override fun devices() = DeviceListRecord(emptyList(), emptyList())

        override fun peerNames() = PeerNameList(NameSupport.SHORT, "groupn.internal", emptyList())

        override fun services(): ServiceList = services

        override fun setServiceLevel(peer: String, protocol: ServiceProtocol, port: UShort, level: Level?, hub: String?) {
            levels += "$peer/$port" to level
            levelHubs += hub
        }

        override fun localServices() = local

        override fun setLocalServices(services: List<LocalServiceRecord>): List<LocalServiceRecord> {
            local = services
            return services
        }

        override fun freeAddresses(): List<UInt> = listOf(30u, 31u, 32u)

        override fun requestAddress(host: UInt): String {
            taken?.let { throw CoreException.AddressTaken(it) }
            moved = host
            return "10.66.0.$host"
        }

        override fun rules() = rules

        override fun addRule(list: RuleList, value: String, subdomains: Boolean, hub: String?) {
            if (rules.any { it.value == value }) throw CoreException.Invalid("$value is in a list already")
            rules = rules + RuleRecord(list, value, subdomains, false, false, hub)
        }

        override fun updateRule(rule: RuleRecord, list: RuleList, value: String, subdomains: Boolean, hub: String?) {
            rules = rules.map { if (it == rule) RuleRecord(list, value, subdomains, false, false, hub) else it }
        }

        override fun removeRule(rule: RuleRecord) {
            rules = rules - rule
        }

        override fun setApps(list: RuleList, packages: List<String>) {
            rules = rules.filterNot { it.app } + packages.map { RuleRecord(list, it, false, true) }
        }

        override fun importRules(file: String): RulesImport = RulesImport(1u, 2u, emptyList())

        override fun rulesFile(): String = "groupn-rules/3\n"

        override fun diagnostics(client: String) = DiagnosticsReport("report.txt", client)
    }

    @Test
    fun peersAreSortedSearchedAndOfflineIsSaid() {
        val gateway = FakeNetwork()
        val model = NetworkModel(gateway, now)

        model.refreshDevices()
        val list = (model.devices.value as Loaded.Ready).value
        assertEquals(listOf("desk-01", "nas-04"), list.devices.map { it.name })
        assertEquals(listOf("nas-04"), Devices.visible(list, "NAS").map { it.name })
        assertEquals(listOf("desk-01"), Devices.visible(list, "10.66.0.22").map { it.name })

        gateway.offline = true
        model.refreshDevices()
        assertTrue((model.devices.value as Loaded.Failed).offline)
    }

    @Test
    fun onlyFailuresGoBeforeTheListsAreReadAgain() {
        val gateway = FakeNetwork().apply { offline = true }
        val model = NetworkModel(gateway, now)
        model.refreshDevices()
        model.refreshPeers()
        model.refreshServices()

        model.forgetFailures()

        assertEquals(Loaded.Loading, model.devices.value)
        assertEquals(Loaded.Loading, model.peers.value)
        assertEquals(gateway.services, (model.services.value as Loaded.Ready).value)
    }

    @Test
    fun anAnswerThatALaterReadOvertookIsDropped() {
        val waiting = mutableListOf<() -> Unit>()
        val gateway = FakeNetwork().apply { offline = true }
        val model = NetworkModel(gateway) { waiting += it }
        model.refreshDevices()
        model.refreshDevices()

        gateway.offline = false
        waiting[1]()
        gateway.offline = true
        waiting[0]()

        assertTrue(model.devices.value is Loaded.Ready)
    }

    @Test
    fun servicesAreGroupedByPeerAndALevelIsSetThenRead() {
        val gateway = FakeNetwork()
        val model = NetworkModel(gateway, now)
        model.refreshServices()
        val list = (model.services.value as Loaded.Ready).value

        val groups = NetworkModel.byPeer(list)
        assertEquals(listOf("desk-01", "nas-04"), groups.map { it.first })
        assertEquals(listOf("Remote desktop", "SSH"), groups[0].second.map { it.name })
        assertEquals(Level.LAN, NetworkModel.effective(list.services[0]))
        assertEquals(Level.FULL, NetworkModel.effective(list.services[0].copy(local = Level.FULL)))

        model.setLevel(list.services[1], Level.FULL)
        model.setLevel(list.services[1], null)
        assertEquals(listOf("desk-01/3389" to Level.FULL, "desk-01/3389" to null), gateway.levels)
        assertEquals(listOf(null, null), gateway.levelHubs)
    }

    @Test
    fun aLevelForOneHubStaysThereUntilItIsMadeForEveryHub() {
        val gateway = FakeNetwork()
        val model = NetworkModel(gateway, now)
        model.showHubs(selected("home"))
        val everywhere = service("desk-01", "SSH", 22u).copy(local = Level.FULL)
        val homeOnly = everywhere.copy(localForHub = true)
        fun calls(change: () -> Unit): List<Pair<Level?, String?>> {
            gateway.levels.clear()
            gateway.levelHubs.clear()
            change()
            return gateway.levels.map { it.second }.zip(gateway.levelHubs)
        }

        assertEquals(listOf(Level.FULL to "id-home", null to null), calls { model.setHubOnly(everywhere, true) })
        assertEquals(listOf(Level.FULL to null, null to "id-home"), calls { model.setHubOnly(homeOnly, false) })
        assertEquals(listOf(Level.LAN to "id-home"), calls { model.setLevel(homeOnly, Level.LAN) })
        assertEquals(listOf(null to "id-home", null to null), calls { model.setLevel(homeOnly, null) })
        assertTrue(calls { model.setHubOnly(homeOnly, true) }.isEmpty())

        assertEquals("Access: always, only with home · set by you", accessLine(homeOnly, "home"))
        assertEquals("Access: always, even while off · set by you", accessLine(everywhere, "home"))
        assertEquals("Access: follows the profile", accessLine(service("desk-01", "SSH", 22u), null))
    }

    @Test
    fun anotherSelectedHubsListsReplaceTheOnesBefore() {
        val gateway = FakeNetwork()
        var duringRead = {}
        val slow = object : NetworkGateway by gateway {
            override fun peers(): List<PeerRecord> = gateway.peers().also { duringRead() }
        }
        val model = NetworkModel(slow, now)
        model.showHubs(selected("home"))
        model.refreshPeers()
        model.refreshDevices()
        assertTrue(model.peers.value is Loaded.Ready)

        model.showHubs(selected("office"))
        assertEquals(Loaded.Loading, model.peers.value)
        assertEquals(Loaded.Loading, model.devices.value)

        duringRead = { model.showHubs(selected("lab")) }
        model.refreshPeers()
        assertEquals("office's peers are not shown as lab's", Loaded.Loading, model.peers.value)
    }

    @Test
    fun peersOfOneNameAreToldApartByAddress() {
        val twins = listOf(peer("desk-01", "10.66.0.22"), peer("desk-01", "10.66.0.23"), peer("nas-04", "10.66.0.24"))

        assertNull(NetworkModel.addressOf(twins, "desk-01"))
        assertEquals("10.66.0.24", NetworkModel.addressOf(twins, "nas-04"))
        assertEquals("desk-01 or 10.201.0.22", tech.mehran.groupn.Strings.peerSearchHint("10.201.0.31"))
    }

    @Test
    fun thisPhonesServicesAreReadWithoutAskingAHub() {
        val files = LocalServiceRecord("Files", ServiceProtocol.TCP, 8080u, Level.LAN, true)
        val model = NetworkModel(FakeNetwork().apply { local = listOf(files) }, now)

        model.refreshLocalServices()

        assertEquals(listOf(files), model.local.value)
        assertEquals(Loaded.Loading, model.services.value)
    }

    @Test
    fun aLocalServiceOnTheSamePortReplacesTheOneBefore() {
        val gateway = FakeNetwork()
        val model = NetworkModel(gateway, now)
        var refusal: String? = "unset"

        model.addLocal(LocalServiceRecord("Files", ServiceProtocol.TCP, 8080u, Level.LAN, true)) { refusal = it }
        model.addLocal(LocalServiceRecord("Share", ServiceProtocol.TCP, 8080u, Level.FULL, true)) {}
        model.setAnnounced(model.local.value[0], false)

        assertNull(refusal)
        assertEquals(1, gateway.local.size)
        assertEquals("Share", gateway.local[0].name)
        assertFalse(gateway.local[0].announced)
    }

    @Test
    fun anAddressIsCheckedThenMovedOrRefusedWithWhoHasIt() {
        val gateway = FakeNetwork()
        val change = AddressChange(gateway, now, "10.66.0.21")
        change.load()
        assertEquals("10.66.0.", change.prefix)
        assertEquals(listOf(30u, 31u, 32u), change.free.value)

        change.type("300")
        change.submit()
        assertEquals(tech.mehran.groupn.Strings.HOST_RANGE, change.error.value)
        change.type("21")
        change.submit()
        assertTrue(change.error.value!!.contains("10.66.0.21"))

        gateway.taken = "desk-01"
        change.type("22")
        change.submit()
        assertEquals("desk-01 already uses 10.66.0.22. Choose another number.", change.error.value)

        gateway.taken = null
        change.type("3x0")
        change.submit()
        assertEquals(30u, gateway.moved)
        assertEquals("10.66.0.30", change.moved.value)
    }

    @Test
    fun rulesAreFilteredByTheirList() {
        val rules = listOf(
            RuleRecord(RuleList.ALWAYS, "example.com", true, false),
            RuleRecord(RuleList.NEVER, "media.example.com", true, false),
            RuleRecord(RuleList.NEVER, "203.0.113.7", false, false),
            RuleRecord(RuleList.NEVER, "com.discord", false, true),
        )

        assertEquals(4, RulesModel.count(rules, RuleFilter.ALL))
        assertEquals(1, RulesModel.count(rules, RuleFilter.ALWAYS))
        assertEquals(3, RulesModel.count(rules, RuleFilter.NEVER))
        assertEquals(1, RulesModel.count(rules, RuleFilter.APPS))
    }

    @Test
    fun theAppModeFollowsTheRulesAndASwitchWithAppsAsksFirst() {
        val gateway = FakeNetwork()
        val model = RulesModel(gateway, now)
        model.refresh()
        assertEquals(AppMode.ALL_EXCEPT, model.mode.value)

        model.pickMode(AppMode.ONLY_THESE)
        assertEquals(AppMode.ONLY_THESE, model.mode.value)
        model.saveApps(listOf("org.mozilla.firefox"))
        assertEquals(RuleList.ALWAYS, gateway.rules.single().list)

        model.pickMode(AppMode.ALL_EXCEPT)
        assertEquals(AppMode.ALL_EXCEPT, model.pendingMode.value)
        assertEquals(AppMode.ONLY_THESE, model.mode.value)
        model.confirmMode()
        assertEquals(AppMode.ALL_EXCEPT, model.mode.value)
        assertTrue(gateway.rules.isEmpty())
    }

    @Test
    fun thePickerHidesSystemAppsUnlessChosenOrAsked() {
        val apps = listOf(
            InstalledApp("Firefox", "org.mozilla.firefox", false),
            InstalledApp("Phone services", "com.android.phone", true),
            InstalledApp("Bluetooth", "com.android.bluetooth", true),
        )

        assertEquals(listOf("Firefox"), AppPickerModel.visible(apps, emptySet(), "", false).map { it.label })
        assertEquals(2, AppPickerModel.visible(apps, setOf("com.android.phone"), "", false).size)
        assertEquals(3, AppPickerModel.visible(apps, emptySet(), "", true).size)
        assertEquals(listOf("Bluetooth"), AppPickerModel.visible(apps, emptySet(), "blue", true).map { it.label })

        val picker = AppPickerModel({ apps + InstalledApp("GrouPN", "tech.mehran.groupn", false) }, now, setOf("org.mozilla.firefox"), "tech.mehran.groupn")
        picker.load()
        picker.toggle("org.mozilla.firefox")
        picker.toggle("com.android.phone")
        assertEquals(3, picker.apps.value!!.size)
        assertEquals(setOf("com.android.phone"), picker.chosen.value)
    }

    @Test
    fun chosenNetworksAllowOnlyTheirWifiNamesAndMobileData() {
        val choice = NetworkChoice(onlyChosen = true, wifi = setOf("Home Wi-Fi"), mobile = false)

        assertTrue(NetworkChoice().allows(NetworkNow.Wifi("Office Wi-Fi")))
        assertTrue(choice.allows(NetworkNow.Wifi("Home Wi-Fi")))
        assertFalse(choice.allows(NetworkNow.Wifi("Office Wi-Fi")))
        assertTrue(choice.allows(NetworkNow.Wifi(null)))
        assertFalse(choice.allows(NetworkNow.Mobile))
        assertTrue(choice.copy(mobile = true).allows(NetworkNow.Mobile))
        assertTrue(choice.allows(NetworkNow.Other))
        assertTrue(choice.allows(NetworkNow.None))
    }

    @Test
    fun wifiNamesLoseAndroidsQuotesAndHiddenOnesAreUnknown() {
        assertEquals("Home Wi-Fi", NetworkWatch.cleanName("\"Home Wi-Fi\""))
        assertEquals("plain", NetworkWatch.cleanName("plain"))
        assertNull(NetworkWatch.cleanName("<unknown ssid>"))
        assertNull(NetworkWatch.cleanName(null))
    }

    @Test
    fun thePausedStatusSaysWhereGroupnRuns() {
        val choice = NetworkChoice(onlyChosen = true, wifi = setOf("Home Wi-Fi"), mobile = true)

        assertEquals("Runs on Home Wi-Fi and Mobile data only", runsOnLine(choice))
        assertEquals(NetworkCard("Office Wi-Fi", "Not one of yours"), networkCard(NetworkNow.Wifi("Office Wi-Fi"), paused = true))
        assertEquals(NetworkCard("Wi-Fi", "Tunnel and direct"), networkCard(NetworkNow.Wifi(null), paused = false))
    }

    @Test
    fun theTileIsUnavailableWithoutABundleAndOpensTheAppBeforeConsent() {
        val full = uniffi.mobile_core.Selection(uniffi.mobile_core.Profile.FULL, uniffi.mobile_core.ExitRoute.REALITY)
        val off = AppModelTest.status(full)
        val connected = off.copy(connection = uniffi.mobile_core.Connection.Connected(full, 1_800_000_000))

        val none = tech.mehran.groupn.vpn.GroupnTileService.look(AppModelTest.status(null), paused = false, needsConsent = false)
        assertEquals(android.service.quicksettings.Tile.STATE_UNAVAILABLE, none.state)
        assertTrue(none.opensApp)
        assertTrue(tech.mehran.groupn.vpn.GroupnTileService.look(off, paused = false, needsConsent = true).opensApp)
        val on = tech.mehran.groupn.vpn.GroupnTileService.look(connected, paused = false, needsConsent = false)
        assertEquals(android.service.quicksettings.Tile.STATE_ACTIVE, on.state)
        assertEquals("Connected · Full", on.subtitle)
        assertEquals("Off on this network", tech.mehran.groupn.vpn.GroupnTileService.look(off, paused = true, needsConsent = false).subtitle)
    }

    companion object {
        fun peer(name: String, address: String) = PeerRecord(name, address, PeerKind.COMPUTER, true, 1_800_000_000, emptyList())

        fun service(peer: String, name: String, port: UShort) =
            ServiceRecord(peer, name, ServiceProtocol.TCP, port, ServiceReach.REACHABLE, Level.LAN, null)
    }
}
