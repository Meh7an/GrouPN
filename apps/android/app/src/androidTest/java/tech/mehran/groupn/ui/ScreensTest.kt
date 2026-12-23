package tech.mehran.groupn.ui

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import tech.mehran.groupn.ui.theme.GroupnTheme
import uniffi.mobile_core.BundleKind
import uniffi.mobile_core.BundlePreview
import uniffi.mobile_core.Connection
import uniffi.mobile_core.ExitRoute
import uniffi.mobile_core.Level
import uniffi.mobile_core.PeerKind
import uniffi.mobile_core.PeerRecord
import uniffi.mobile_core.Profile
import uniffi.mobile_core.RouteState
import uniffi.mobile_core.Routes
import uniffi.mobile_core.Selection
import uniffi.mobile_core.ServiceList
import uniffi.mobile_core.ServiceProtocol
import uniffi.mobile_core.ServiceReach
import uniffi.mobile_core.ServiceRecord
import uniffi.mobile_core.Status

@RunWith(AndroidJUnit4::class)
class ScreensTest {
    @get:Rule
    val compose = createComposeRule()

    private val preview = BundlePreview("phone-04", BundleKind.GROUPN_PHONE, "10.66.0.24", listOf(ExitRoute.REALITY))

    @Test
    fun reviewShowsTheDeviceAndPicksAProfile() {
        var picked: Profile? = null
        var imported = false
        compose.setContent {
            GroupnTheme {
                ReviewScreen(preview, Profile.FULL, null, back = {}, pick = { picked = it }, import = { imported = true })
            }
        }

        compose.onNodeWithText("phone-04 · Android phone").assertExists()
        compose.onNodeWithText("10.66.0.24").assertExists()
        compose.onNodeWithText("Full").assertIsSelected()
        compose.onNodeWithText("LAN").performClick()
        compose.onNodeWithText("Import and connect").performClick()

        assertEquals(Profile.LAN, picked)
        assertTrue(imported)
    }

    @Test
    fun aComputersBundleSaysWhereItBelongs() {
        var scanned = false
        compose.setContent {
            GroupnTheme {
                WrongBundleScreen(
                    preview.copy(name = "desk-01", kind = BundleKind.COMPUTER),
                    scanAgain = { scanned = true },
                    openFile = {},
                )
            }
        }

        compose.onNodeWithText("This bundle is for a computer").assertExists()
        compose.onNodeWithText("Scan again").performClick()
        assertTrue(scanned)
    }

    @Test
    fun connectedStatusOffersDisconnectAndReadsItsRoutes() {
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
        var toggled = false
        var exit = false
        val text = StatusText.of(status) { "09:14" }
        compose.setContent {
            GroupnTheme {
                StatusTab(
                    status,
                    text,
                    null,
                    NetworkCard("Home Wi-Fi", "Tunnel and direct"),
                    text.rulesLine,
                    toggle = { toggled = true },
                    pick = {},
                    openHubs = {},
                    openExit = { exit = true },
                    openAddress = {},
                    openNetwork = {},
                    editRules = {},
                )
            }
        }

        compose.onNodeWithText("Connected").assertExists()
        compose.onNodeWithContentDescription(
            "Routes now: LAN · through the VPN; Internet · through REALITY",
        ).assertExists()
        compose.onNodeWithText("Home Wi-Fi").assertExists()
        compose.onNodeWithText("Disconnect").performClick()
        compose.onNodeWithText("REALITY").performClick()
        assertTrue(toggled)
        assertTrue(exit)
    }

    @Test
    fun theTabsSwitchFromTheNavigationBar() {
        var picked: Tab? = null
        compose.setContent {
            GroupnTheme {
                MainScreen(Tab.STATUS, select = { picked = it }, title = "GrouPN", snackbar = androidx.compose.material3.SnackbarHostState()) {}
            }
        }

        compose.onNodeWithText("Rules").performClick()
        assertEquals(Tab.RULES, picked)
    }

    @Test
    fun peersListAndAServiceLevelMenu() {
        val peers = listOf(
            PeerRecord("desk-01", "10.66.0.22", PeerKind.COMPUTER, true, 1_800_000_000, emptyList()),
            PeerRecord("laptop-02", "10.66.0.25", PeerKind.COMPUTER, false, null, emptyList()),
        )
        val ssh = ServiceRecord("desk-01", "SSH", ServiceProtocol.TCP, 22u, ServiceReach.REACHABLE, Level.LAN, null)
        var level: Level? = null
        compose.setContent {
            GroupnTheme {
                ServicesTab(
                    Loaded.Ready(ServiceList(listOf(ssh), null)),
                    peers,
                    emptyList(),
                    hub = null,
                    changeHub = {},
                    setLevel = { _, chosen -> level = chosen },
                    setHubOnly = { _, _ -> },
                    addService = {},
                    removeLocal = {},
                    announce = { _, _ -> },
                    retry = {},
                )
            }
        }

        compose.onNodeWithText("desk-01 · 10.66.0.22").assertExists()
        compose.onNodeWithText("This phone announces no services.").assertExists()
        compose.onNodeWithContentDescription("Access for SSH").performClick()
        compose.onNodeWithText("Always, even while off").performClick()
        assertEquals(Level.FULL, level)
    }

    @Test
    fun noRulesOffersToAddOrImport() {
        var added = false
        compose.setContent {
            GroupnTheme {
                RulesTab(
                    emptyList(),
                    emptyList(),
                    RuleFilter.ALL,
                    AppMode.ALL_EXCEPT,
                    emptyMap(),
                    icons = { null },
                    show = {},
                    actions = RuleActions({}, {}, {}),
                    pickMode = {},
                    chooseApps = {},
                    add = { added = true },
                    importFile = {},
                )
            }
        }

        compose.onNodeWithText("No rules yet").assertExists()
        compose.onNodeWithText("Import a rules file").assertExists()
        compose.onNodeWithText("Add rule").performClick()
        assertTrue(added)
    }

    @Test
    fun aHubsRadioAndItsButtonAreSeparateTargets() {
        val calls = mutableListOf<String>()
        compose.setContent {
            GroupnTheme {
                HubsScreen(TestHubs.page, emptyList(), null, androidx.compose.material3.SnackbarHostState(), TestHubs.actions(calls))
            }
        }

        compose.onNodeWithText("home").assertIsSelected()
        compose.onNodeWithContentDescription("Disconnect office").performClick()
        compose.onNodeWithText("office").performClick()
        assertEquals(listOf("disconnect office", "select office"), calls)

        compose.onNodeWithContentDescription("More for home").performClick()
        compose.onNodeWithText("Remove home (select another hub first)").assertIsNotEnabled()
        compose.onNodeWithText("Rename home…").performClick()
        assertEquals("rename home", calls.last())
    }

    @Test
    fun aHubBeingSelectedSaysSoInItsRow() {
        compose.setContent {
            GroupnTheme {
                val page = TestHubs.page.copy(busy = true, selecting = "office")
                HubsScreen(page, emptyList(), null, androidx.compose.material3.SnackbarHostState(), TestHubs.actions(mutableListOf()))
            }
        }

        compose.onNodeWithText("Connected · selecting…").assertExists()
        compose.onNodeWithText("home").assertIsSelected()
    }

    @Test
    fun aRulesHubIsPickedUnderThrough() {
        var form by mutableStateOf(RuleForm(value = "tcp/443"))
        compose.setContent {
            GroupnTheme {
                RuleSheet(form, TestHubs.page.hubs, edit = { form = it(form) }, save = {}, chooseApps = {}, close = {})
            }
        }

        compose.onNodeWithText("Port rules cover public addresses only. Your LANs are not affected.").assertExists()
        compose.onNodeWithText("Include subdomains").assertDoesNotExist()
        compose.onNodeWithText("Selected hub (home now)").performClick()
        compose.onNodeWithText("lab (off)").performClick()
        assertEquals("lab", form.hub)
        compose.onNodeWithText("lab is off. GrouPN still uses it for this rule, without joining its LAN.").assertExists()

        compose.onNodeWithText("Never via VPN, even while connected").performClick()
        compose.onNodeWithText("Through").assertDoesNotExist()
    }
}
