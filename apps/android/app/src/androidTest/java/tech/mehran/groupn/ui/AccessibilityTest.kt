package tech.mehran.groupn.ui

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.requiredWidth
import androidx.compose.material3.SnackbarHostState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.dp
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import tech.mehran.groupn.ui.theme.GroupnTheme
import tech.mehran.groupn.update.AppUpdates
import tech.mehran.groupn.vpn.NetworkChoice
import uniffi.mobile_core.BundleKind
import uniffi.mobile_core.BundlePreview
import uniffi.mobile_core.Connection
import uniffi.mobile_core.ExitRoute
import uniffi.mobile_core.HubListState
import uniffi.mobile_core.HubPreview
import uniffi.mobile_core.Level
import uniffi.mobile_core.PeerKind
import uniffi.mobile_core.PeerRecord
import uniffi.mobile_core.Profile
import uniffi.mobile_core.RouteState
import uniffi.mobile_core.Routes
import uniffi.mobile_core.RuleList
import uniffi.mobile_core.RuleRecord
import uniffi.mobile_core.Selection
import uniffi.mobile_core.ServiceList
import uniffi.mobile_core.ServiceProtocol
import uniffi.mobile_core.ServiceReach
import uniffi.mobile_core.ServiceRecord
import uniffi.mobile_core.Status

@RunWith(AndroidJUnit4::class)
class AccessibilityTest {
    @get:Rule
    val compose = createComposeRule()

    private fun check(content: @Composable () -> Unit) {
        compose.setContent { GroupnTheme { content() } }
        val controls = compose.onAllNodes(hasClickAction()).fetchSemanticsNodes()
        assertTrue("no controls found", controls.isNotEmpty())
        controls.forEach { node ->
            val label = listOfNotNull(
                node.config.getOrNull(SemanticsProperties.ContentDescription),
                node.config.getOrNull(SemanticsProperties.Text)?.map { it.text },
            ).flatten().joinToString(" ")
            val touch = node.touchBoundsInRoot
            val size = with(compose.density) { touch.width.toDp() to touch.height.toDp() }
            assertTrue("a control without a name at $touch", label.isNotBlank())
            if (touch.isEmpty) return@forEach
            assertTrue("\"$label\" is ${size.first} x ${size.second}, under 48 x 48 dp", size.first >= 48.dp && size.second >= 48.dp)
        }
    }

    @Test
    fun review() = check {
        ReviewScreen(
            BundlePreview("phone-04", BundleKind.GROUPN_PHONE, "10.66.0.24", listOf(ExitRoute.REALITY)),
            Profile.FULL,
            null,
            back = {},
            pick = {},
            import = {},
        )
    }

    @Test
    fun connectedStatus() {
        val full = Selection(Profile.FULL, ExitRoute.REALITY)
        val status = Status(
            connection = Connection.Connected(full, 1_800_000_000),
            selection = full,
            exits = listOf(ExitRoute.REALITY),
            routes = Routes(RouteState.THROUGH, RouteState.THROUGH, null, null),
            alwaysRules = 0u,
            neverRules = 0u,
            servicesKept = 0u,
            address = "10.66.0.24",
            tunnel = null,
            checkedAt = null,
        )
        val text = StatusText.of(status) { "09:14" }
        check {
            StatusTab(status, text, null, NetworkCard("Home Wi-Fi", "Tunnel and direct"), text.rulesLine, {}, {}, {}, {}, {}, {}, {})
        }
    }

    @Test
    fun peersOfTwoHubs() = check {
        PeersTab(Loaded.Ready(TestDevices.list(HubListState.LAST_KNOWN)), TestHubs.status(), "", {}, {}, {}, {}, TestDevices.names())
    }

    @Composable
    private fun NasPage(hasDnsProvider: Boolean) {
        val page = Devices.page(TestHubs.status(), TestDevices.list(), TestDevices.nas(), TestDevices.names(hasDnsProvider))
        PeerDetailScreen(page, Loaded.Ready(ServiceList(emptyList(), null)), {}, {})
    }

    @Test
    fun aPeerOnTwoHubs() = check { NasPage(hasDnsProvider = false) }

    @Test
    fun aPeerWithoutNamesThatWork() = check { NasPage(hasDnsProvider = true) }

    @Test
    fun aMissingLocalNetworkPermissionAtTheLargestFont() = check {
        CompositionLocalProvider(LocalDensity provides Density(LocalDensity.current.density, fontScale = 2f)) {
            val access = LocalNetworkAccess.SETTINGS
            PeersTab(Loaded.Loading, TestHubs.status(), "", {}, {}, {}, {}, instead = {
                LocalNetworkPage(LocalNetwork.inPlaceOfPeers(TestHubs.page.hubs, access)!!, LocalNetworkPermit(access, {}, {}))
            })
        }
    }

    @Test
    fun services() = check {
        ServicesTab(
            Loaded.Ready(ServiceList(listOf(ServiceRecord("desk-01", "SSH", ServiceProtocol.TCP, 22u, ServiceReach.REACHABLE, Level.LAN, null)), null)),
            listOf(PeerRecord("desk-01", "10.66.0.22", PeerKind.COMPUTER, true, 1_800_000_000, emptyList())),
            emptyList(),
            hub = "home",
            changeHub = {},
            setLevel = { _, _ -> },
            setHubOnly = { _, _ -> },
            addService = {},
            removeLocal = {},
            announce = { _, _ -> },
            retry = {},
        )
    }

    @Test
    fun rulesWithTags() {
        check {
            RulesTab(
                listOf(RuleRecord(RuleList.ALWAYS, "example.com", true, false), RuleRecord(RuleList.NEVER, "bank.example", false, false)),
                TestHubs.page.hubs,
                RuleFilter.ALL,
                AppMode.ALL_EXCEPT,
                emptyMap(),
                icons = { null },
                show = {},
                actions = RuleActions({}, {}, {}),
                pickMode = {},
                chooseApps = {},
                add = {},
                importFile = {},
            )
        }
        compose.onNodeWithContentDescription("Always via VPN").assertExists()
        compose.onNodeWithContentDescription("Never via VPN").assertExists()
    }

    @Test
    fun hubs() = check {
        HubsScreen(TestHubs.page, emptyList(), null, SnackbarHostState(), TestHubs.actions(mutableListOf()))
    }

    @Test
    fun hubsAtTheLargestFont() = check {
        CompositionLocalProvider(LocalDensity provides Density(LocalDensity.current.density, fontScale = 2f)) {
            HubsScreen(TestHubs.page.copy(max = 3), emptyList(), null, SnackbarHostState(), TestHubs.actions(mutableListOf()))
        }
    }

    @Test
    fun theBarsLabelsStayWholeAtTheLargestFont() {
        check {
            CompositionLocalProvider(LocalDensity provides Density(LocalDensity.current.density, fontScale = 2f)) {
                Box(Modifier.requiredWidth(320.dp)) {
                    MainScreen(Tab.STATUS, select = {}, title = "GrouPN", snackbar = SnackbarHostState()) {}
                }
            }
        }
        Tab.entries.forEach { tab ->
            val layouts = mutableListOf<TextLayoutResult>()
            compose.onNodeWithText(tab.label, useUnmergedTree = true)
                .performSemanticsAction(SemanticsActions.GetTextLayoutResult) { it(layouts) }
            assertEquals("lines of ${tab.label}", 1, layouts.single().lineCount)
            assertFalse("${tab.label} is cut", layouts.single().hasVisualOverflow)
        }
    }

    @Test
    fun severalHubsStatus() {
        val status = Status(
            connection = TestHubs.ON,
            selection = TestHubs.FULL,
            exits = listOf(ExitRoute.REALITY),
            routes = Routes(RouteState.THROUGH, RouteState.THROUGH, null, null),
            alwaysRules = 0u,
            neverRules = 0u,
            servicesKept = 0u,
            address = "10.201.0.31",
            tunnel = null,
            checkedAt = null,
            hubs = TestHubs.page.hubs,
            maxHubs = 8u,
        )
        val text = StatusText.of(status) { "09:14" }
        check {
            StatusTab(status, text, null, NetworkCard("Home Wi-Fi", "Tunnel and direct"), text.rulesLine, {}, {}, {}, {}, {}, {}, {})
        }
    }

    @Test
    fun addHub() = review(replaces = false)

    @Test
    fun replaceHub() = review(replaces = true)

    private fun review(replaces: Boolean) = check {
        val preview = BundlePreview("phone-04", BundleKind.GROUPN_PHONE, "10.201.1.31", listOf(ExitRoute.REALITY))
        HubReviewScreen(
            HubReview(preview, ByteArray(0), HubPreview("office", "office", replaces), "office", if (replaces) "10.201.1.30" else null),
            selected = "home",
            limit = null,
            backLabel = "Back to Hubs",
            back = {},
            typeName = {},
            import = {},
        )
    }

    @Test
    fun settings() = check {
        SettingsScreen(
            AlwaysOn(alwaysOn = true, lockdown = false),
            NetworkChoice(),
            alerts = true,
            back = {},
            openVpnSettings = {},
            openNetwork = {},
            setAlerts = {},
            version = "0.2.4",
            openLicenses = {},
            localNetwork = {
                LocalNetworkSection(
                    on = true,
                    listOf(LocalNetworkNote("Android doesn't let GrouPN use your local network", "Until you allow it.")),
                    LocalNetworkAccess.ASK,
                    error = null,
                    change = {},
                    allow = {},
                    openAppSettings = {},
                )
            },
            updates = { AppUpdates.Section() },
        )
    }

    @Test
    fun licenses() = check {
        LicensesScreen(load = { "GrouPN third-party notices\n\nApache License\nVersion 2.0" }, back = {})
    }
}
