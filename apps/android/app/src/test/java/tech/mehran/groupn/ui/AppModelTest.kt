package tech.mehran.groupn.ui

import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import tech.mehran.groupn.core.CoreGateway
import tech.mehran.groupn.core.HubsGateway
import uniffi.mobile_core.BundleKind
import uniffi.mobile_core.BundlePreview
import uniffi.mobile_core.Connection
import uniffi.mobile_core.CoreException
import uniffi.mobile_core.ExitRoute
import uniffi.mobile_core.HubImport
import uniffi.mobile_core.HubPreview
import uniffi.mobile_core.Profile
import uniffi.mobile_core.Routes
import uniffi.mobile_core.Selection
import uniffi.mobile_core.Status

class AppModelTest {
    private class FakeCore(var kind: BundleKind = BundleKind.GROUPN_PHONE) : CoreGateway, HubsGateway {
        val flow = MutableStateFlow<Status?>(status(null))
        override val status: StateFlow<Status?> = flow
        val imported = mutableListOf<Selection>()
        val names = mutableListOf<String?>()
        var found = HubPreview("id-office", "office", replaces = false)
        var refusal: Exception? = null

        override fun preview(bundle: ByteArray): BundlePreview {
            if (bundle.decodeToString() == "junk") throw IllegalArgumentException("not a bundle")
            return BundlePreview("phone-04", kind, "10.66.0.24", listOf(ExitRoute.REALITY, ExitRoute.CDN))
        }

        override fun previewHub(bundle: ByteArray) = found

        override fun importHub(bundle: ByteArray, selection: Selection, name: String?): HubImport {
            refusal?.let { throw it }
            imported += selection
            names += name
            if (flow.value?.selection == null) flow.value = status(selection)
            return HubImport(found.id, name ?: found.name, selected = false, wasOn = false)
        }

        override fun connectHub(id: String) = error("the activity connects it")

        override fun disconnectHub(id: String) = Unit

        override fun selectHub(id: String) = Unit

        override fun renameHub(id: String, name: String) = name

        override fun removeHub(id: String) = Unit

        override fun setLanDirect(on: Boolean) = Unit

        override fun select(selection: Selection) {
            flow.value = status(selection)
        }
    }

    private class FakePermissions(
        var localNetwork: Boolean = false,
        var vpnConsent: Boolean = true,
        var notifications: Boolean = true,
        var other: AnotherVpn? = null,
    ) : Permissions {
        override fun needsLocalNetwork() = localNetwork

        override fun needsVpnConsent() = vpnConsent

        override fun shouldAskNotifications() = notifications

        override fun anotherVpn() = other
    }

    @Test
    fun firstRunScansThenReviewsAGroupnPhonesBundle() {
        val core = FakeCore()
        val model = AppModel(core, core, FakePermissions())
        model.open()
        assertEquals(Screen.Scan, model.screen.value)

        model.read("bundle".toByteArray())

        val review = model.screen.value as Screen.Review
        assertEquals("phone-04", review.preview.name)
        assertEquals(Profile.FULL, review.profile)
        model.pickProfile(Profile.LAN)
        assertEquals(Profile.LAN, (model.screen.value as Screen.Review).profile)
    }

    @Test
    fun aBundleForAnotherDeviceOrNoBundleShowsWhy() {
        val core = FakeCore(BundleKind.COMPUTER)
        val model = AppModel(core, core, FakePermissions())

        model.read("bundle".toByteArray())
        assertEquals(BundleKind.COMPUTER, (model.screen.value as Screen.WrongBundle).preview?.kind)

        model.read("junk".toByteArray())
        assertNull((model.screen.value as Screen.WrongBundle).preview)
        assertTrue(model.back())
        assertEquals(Screen.Scan, model.screen.value)
    }

    @Test
    fun importAsksLocalNetworkThenVpnThenStartsAndAsksNotifications() {
        val core = FakeCore()
        val permissions = FakePermissions(localNetwork = true)
        val model = AppModel(core, core, permissions)
        model.read("bundle".toByteArray())

        model.importAndConnect()
        assertEquals(listOf(Selection(Profile.FULL, ExitRoute.REALITY)), core.imported)
        assertEquals(Sheet.LOCAL_NETWORK, model.sheet.value)

        model.continueLocalNetwork()
        assertEquals(Request.LocalNetwork, model.request.value)
        model.localNetworkDone()
        assertEquals(Screen.VpnPermission, model.screen.value)

        model.askVpnNow()
        assertEquals(Request.Vpn, model.request.value)
        model.vpnAnswered(true)
        assertEquals(Request.StartVpn(Selection(Profile.FULL, ExitRoute.REALITY)), model.request.value)
        assertEquals(Screen.Status, model.screen.value)
        assertEquals(Sheet.NOTIFICATIONS, model.sheet.value)
    }

    @Test
    fun aRefusedVpnShowsTheRefusalAndTryAgainAsksAgain() {
        val core = FakeCore()
        val model = AppModel(core, core, FakePermissions())
        model.read("bundle".toByteArray())
        model.importAndConnect()
        model.askVpnNow()

        model.vpnAnswered(false)

        assertEquals(Screen.VpnRefused, model.screen.value)
        model.askVpnNow()
        assertEquals(Request.Vpn, model.request.value)
    }

    @Test
    fun laterConnectsGoStraightToAndroidsDialogOrTheService() {
        val core = FakeCore()
        core.flow.value = status(Selection(Profile.LAN, ExitRoute.REALITY))
        val permissions = FakePermissions(notifications = false)
        val model = AppModel(core, core, permissions)
        model.open()
        assertEquals(Screen.Status, model.screen.value)

        model.connect()
        assertEquals(Request.Vpn, model.request.value)

        permissions.vpnConsent = false
        model.requestDone()
        model.connect()
        assertEquals(Request.StartVpn(null), model.request.value)
        assertNull(model.sheet.value)
        assertFalse(model.back())
    }

    @Test
    fun theProfileButtonsAndTheExitSheetSelectInPlace() {
        val core = FakeCore()
        core.flow.value = status(Selection(Profile.LAN, ExitRoute.CDN))
        val model = AppModel(core, core, FakePermissions())

        model.select(Profile.INTERNET)
        model.selectExit(ExitRoute.REALITY)

        assertEquals(Selection(Profile.INTERNET, ExitRoute.REALITY), core.status.value?.selection)
    }

    @Test
    fun aRefusalWhileAnotherVpnIsUpAsksToTurnItOff() {
        val core = FakeCore()
        core.flow.value = status(Selection(Profile.LAN, ExitRoute.REALITY))
        val model = AppModel(core, core, FakePermissions(other = AnotherVpn("sing-box")))
        model.open()
        model.connect()

        model.vpnAnswered(false)

        assertEquals(Screen.Status, model.screen.value)
        assertEquals(AnotherVpn("sing-box"), model.anotherVpn.value)
        model.dismissAnotherVpn()
        assertNull(model.anotherVpn.value)
    }

    @Test
    fun backLeavesDetailScreensThenTabsThenTheApp() {
        val core = FakeCore()
        core.flow.value = status(Selection(Profile.LAN, ExitRoute.REALITY))
        val model = AppModel(core, core, FakePermissions())
        model.open()

        model.openTab(Tab.PEERS)
        model.open(Screen.Peer(listOf(DeviceKey("id-home", "desk-01"))))
        assertTrue(model.back())
        assertEquals(Screen.Status, model.screen.value)
        assertEquals(Tab.PEERS, model.tab.value)
        assertTrue(model.back())
        assertEquals(Tab.STATUS, model.tab.value)

        model.openSettings()
        model.open(Screen.Network)
        assertTrue(model.back())
        assertEquals(Screen.Settings, model.screen.value)
        assertTrue(model.back())
        assertFalse(model.back())
    }

    /** A model on a phone that has home, with a bundle for another hub read from Hubs. */
    private fun reviewing(core: FakeCore, permissions: FakePermissions = FakePermissions(vpnConsent = false, notifications = false)): AppModel {
        core.flow.value = SomeHubs.three()
        return AppModel(core, core, permissions).also {
            it.open()
            it.openHubs()
            it.openImport()
            it.read("bundle".toByteArray())
        }
    }

    private fun AppModel.review() = (screen.value as Screen.AddHub).review

    @Test
    fun aSecondBundleIsReviewedAndOnlyAddedOnTheUsersWord() {
        val core = FakeCore()
        val model = reviewing(core)

        assertEquals("office", model.review().name)
        assertTrue(core.imported.isEmpty())
        model.nameHub("my office")
        assertEquals("A name can't contain spaces. Try my-office.", model.review().nameError)
        model.importHub(connects = true)
        assertTrue("a bad name stops the import", core.imported.isEmpty())

        model.nameHub(" work ")
        model.importHub(connects = false)
        assertEquals(listOf<String?>("work"), core.names)
        assertEquals(Screen.Hubs, model.screen.value)
        assertNull(model.request.value)
    }

    @Test
    fun addAndConnectAsksForTheVpnThenConnectsThatHub() {
        val core = FakeCore()
        val permissions = FakePermissions(vpnConsent = true, notifications = false)
        val model = reviewing(core, permissions)

        model.importHub(connects = true)
        assertEquals(Request.Vpn, model.request.value)
        model.vpnAnswered(true)

        assertEquals(Request.ConnectHub("id-office"), model.request.value)
        assertEquals(Screen.Hubs, model.screen.value)
    }

    @Test
    fun aBundleForAHubHereAsksToReplaceItAndKeepsItsName() {
        val core = FakeCore()
        core.found = HubPreview("id-office", "office", replaces = true)
        val model = reviewing(core)

        assertTrue(model.review().replaces)
        assertEquals("10.201.1.31", model.review().addressNow)
        assertTrue(core.imported.isEmpty())
        model.importHub(connects = false)

        assertEquals(listOf<String?>(null), core.names)
        assertEquals(Screen.Hubs, model.screen.value)
    }

    @Test
    fun aRefusedImportStaysOnTheReviewWithTheReason() {
        val core = FakeCore()
        core.refusal = CoreException.Failed("no room")
        val model = reviewing(core)

        model.importHub(connects = true)

        assertEquals("Couldn't import the bundle: no room", model.review().error)
        assertFalse(model.review().importing)
        assertNull(model.request.value)
    }

    @Test
    fun backFromAnImportReturnsToWhereItStarted() {
        val model = reviewing(FakeCore())
        assertEquals("Back to Hubs", model.importBackLabel)
        assertTrue(model.back())
        assertEquals(Screen.Hubs, model.screen.value)
        assertTrue(model.back())
        assertEquals(Screen.Status, model.screen.value)

        model.openImport()
        assertTrue(model.back())
        assertEquals(Screen.Status, model.screen.value)
    }

    @Test
    fun theTilesLongPressOpensHubsOnlyOnceThereIsOne() {
        val core = FakeCore()
        val model = AppModel(core, core, FakePermissions())
        model.open()
        model.openHubs()
        assertEquals(Screen.Scan, model.screen.value)

        core.flow.value = SomeHubs.three()
        model.openHubs()
        assertEquals(Screen.Hubs, model.screen.value)
    }

    @Test
    fun aHubsConnectWaitsForTheRefusedVpnAndReturnsToHubs() {
        val core = FakeCore()
        core.flow.value = SomeHubs.three()
        val model = AppModel(core, core, FakePermissions())
        model.openHubs()
        model.connectHub("id-lab")

        model.vpnAnswered(false)
        assertEquals(Screen.VpnRefused, model.screen.value)
        assertTrue(model.back())
        assertEquals(Screen.Hubs, model.screen.value)
    }

    companion object {
        fun status(selection: Selection?) = Status(
            connection = Connection.Off,
            selection = selection,
            exits = listOf(ExitRoute.REALITY),
            routes = Routes(null, null, null, null),
            alwaysRules = 0u,
            neverRules = 0u,
            servicesKept = 0u,
            address = selection?.let { "10.66.0.24" },
            tunnel = null,
            checkedAt = null,
        )
    }
}
