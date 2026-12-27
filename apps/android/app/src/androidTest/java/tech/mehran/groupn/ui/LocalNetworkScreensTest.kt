package tech.mehran.groupn.ui

import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assertIsOff
import androidx.compose.ui.test.assertIsOn
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isToggleable
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import tech.mehran.groupn.ui.theme.GroupnTheme
import uniffi.mobile_core.HubListState
import uniffi.mobile_core.PeerKind
import uniffi.mobile_core.PeerRecord
import uniffi.mobile_core.ServiceList

@RunWith(AndroidJUnit4::class)
class LocalNetworkScreensTest {
    @get:Rule
    val compose = createComposeRule()

    private val nas = PeerRecord("nas-04", "10.66.0.24", PeerKind.COMPUTER, true, 1_800_000_000, emptyList())
    private val desk = PeerRecord("desk-01", "10.66.0.22", PeerKind.COMPUTER, true, 1_800_000_000, emptyList())
    private val refused = listOf(LocalNetworkNote("Android doesn't let GrouPN use your local network", "Until you allow it."))
    private val pause = "pause traffic"

    @Test
    fun theSwitchIsOneTargetThatNamesThePauseOnlyWhileOn() {
        var on by mutableStateOf(true)
        compose.setContent {
            GroupnTheme { LocalNetworkSection(on, emptyList(), LocalNetworkAccess.ALLOWED, null, { on = it }, {}, {}) }
        }

        compose.onNode(isToggleable()).assertIsOn()
        compose.onNodeWithText(pause, substring = true).performClick()

        compose.onNode(isToggleable() and hasText("Use the local network between devices")).assertIsOff()
        compose.onNodeWithText(pause, substring = true).assertDoesNotExist()
    }

    @Test
    fun aMissingPermissionOffersTheDialogAndThenAndroidsSettings() {
        val opened = mutableListOf<String>()
        var on by mutableStateOf(true)
        var access by mutableStateOf(LocalNetworkAccess.ASK)
        compose.setContent {
            GroupnTheme { LocalNetworkSection(on, refused, access, null, {}, { opened += "dialog" }, { opened += "settings" }) }
        }

        compose.onNodeWithText("Allow local network access").performClick()
        access = LocalNetworkAccess.SETTINGS
        compose.onNodeWithText("Open Android settings").performClick()
        assertEquals(listOf("dialog", "settings"), opened)

        on = false
        compose.onNodeWithText("Open Android settings").assertExists()
        access = LocalNetworkAccess.ALLOWED
        compose.onNodeWithText("Open Android settings").assertDoesNotExist()
    }

    /** The page as Peers and Services show it with `hubs`, for each way to the permission. */
    private fun page(access: LocalNetworkAccess, opened: MutableList<String>): @Composable () -> Unit = {
        LocalNetworkPage(
            LocalNetwork.inPlaceOfPeers(TestHubs.page.hubs, access)!!,
            LocalNetworkPermit(access, { opened += "dialog" }, { opened += "settings" }),
        )
    }

    private val reason = hasText("Android doesn't let GrouPN use your local network") and
        hasText("Your hubs' addresses count as local too.", substring = true) and
        SemanticsMatcher.keyIsDefined(SemanticsProperties.LiveRegion)

    @Test
    fun aMissingPermissionTakesThePlaceOfThePeersAndTheirNotices() {
        val opened = mutableListOf<String>()
        val unanswered = Loaded.Ready(TestDevices.list(HubListState.UNANSWERED))
        compose.setContent {
            GroupnTheme { PeersTab(unanswered, TestHubs.status(), "", {}, {}, {}, {}, instead = page(LocalNetworkAccess.ASK, opened)) }
        }

        compose.onNode(reason).assertExists()
        compose.onNodeWithText("office can't be reached").assertDoesNotExist()
        compose.onNodeWithText("Manage hubs").assertDoesNotExist()
        compose.onNodeWithText("Allow local network access").performClick()
        assertEquals(listOf("dialog"), opened)
    }

    @Test
    fun aMissingPermissionLeavesThisPhonesServices() {
        val opened = mutableListOf<String>()
        compose.setContent {
            GroupnTheme {
                ServicesTab(
                    Loaded.Failed("Connect in LAN or Full to reach your server.", offline = true),
                    emptyList(),
                    emptyList(),
                    hub = "home",
                    changeHub = {},
                    setLevel = { _, _ -> },
                    setHubOnly = { _, _ -> },
                    addService = {},
                    removeLocal = {},
                    announce = { _, _ -> },
                    retry = {},
                    instead = page(LocalNetworkAccess.SETTINGS, opened),
                )
            }
        }

        compose.onNode(reason).assertExists()
        compose.onNodeWithText("Connect in LAN or Full to reach your server.").assertDoesNotExist()
        compose.onNodeWithText("Add a service").assertExists()
        compose.onNodeWithText("Open Android settings").performClick()
        assertEquals(listOf("settings"), opened)
    }

    /** Connected to home alone, which reaches nas-04 over the local network. */
    private val status = TestHubs.status().let { status ->
        status.copy(hubs = status.hubs.take(1).map { it.copy(directPeers = listOf(nas.address)) })
    }
    private val list = Devices.of(listOf(desk, nas), status.hubs.single())

    @Test
    fun aPeersRowNamesTheLocalNetwork() {
        compose.setContent {
            GroupnTheme { PeersTab(Loaded.Ready(list), status, "", {}, {}, {}, {}) }
        }

        val local = hasText("Local", substring = true)
        compose.onNode(local and hasText("nas-04")).assertExists()
        compose.onNode(local and hasText("desk-01")).assertDoesNotExist()
    }

    @Test
    fun aPeersPageSaysItsPathInOneElement() {
        compose.setContent {
            GroupnTheme { PeerDetailScreen(Devices.page(status, list, list.devices.first()), Loaded.Ready(ServiceList(emptyList(), null)), {}, {}) }
        }

        compose.onNode(hasText("Path") and hasText("Through home")).assertExists()
    }
}
