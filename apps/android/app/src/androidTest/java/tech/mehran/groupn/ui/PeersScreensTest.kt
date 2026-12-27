package tech.mehran.groupn.ui

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assert
import androidx.compose.ui.test.hasStateDescription
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import tech.mehran.groupn.ui.theme.GroupnTheme
import uniffi.mobile_core.HubListState
import uniffi.mobile_core.Level
import uniffi.mobile_core.ServiceList
import uniffi.mobile_core.ServiceProtocol
import uniffi.mobile_core.ServiceReach
import uniffi.mobile_core.ServiceRecord

/** The Peers tab and a peer's page with the devices of two hubs. */
@RunWith(AndroidJUnit4::class)
class PeersScreensTest {
    @get:Rule
    val compose = createComposeRule()

    private val status = TestHubs.status()
    private val noServices = Loaded.Ready(ServiceList(emptyList(), null))

    @Test
    fun aRowReadsItsAddressesWithTheirHubsAndOpensItsDevice() {
        val opened = mutableListOf<String>()
        compose.setContent {
            GroupnTheme { PeersTab(Loaded.Ready(TestDevices.list()), status, "", {}, {}, { opened += it.addresses.first().address }, {}) }
        }

        compose.onNodeWithText("4 peers on 2 hubs · 4 online").assertExists()
        compose.onNodeWithText("Manage hubs").assertExists()
        val nas = hasText("nas-04") and TestDevices.line("10.201.0.24 on home · 10.201.1.40 on office")
        compose.onNode(nas and TestDevices.line("Online · Computer")).performClick()
        compose.onNode(hasText("desk-01") and TestDevices.line("10.201.1.22 on office")).performClick()
        assertEquals("one name on two devices", listOf("10.201.0.24", "10.201.1.22"), opened)
    }

    @Test
    fun aHubThatStopsAnsweringIsSaidOnceAndItsPeersAreUnknown() {
        var list by mutableStateOf(TestDevices.list())
        compose.setContent { GroupnTheme { PeersTab(Loaded.Ready(list), status, "", {}, {}, {}, {}) } }
        compose.onNodeWithText("office can't be reached").assertDoesNotExist()

        list = TestDevices.list(HubListState.LAST_KNOWN)

        compose.onNode(
            hasText("office can't be reached") and hasText("Its peers show as Unknown until it answers.") and
                SemanticsMatcher.keyIsDefined(SemanticsProperties.LiveRegion),
        ).assertExists()
        compose.onNode(hasText("build-01") and TestDevices.line("Unknown · Computer")).assertExists()
    }

    @Test
    fun aHubWithoutPeersToListLeavesOnlyItsNotice() {
        val list = TestDevices.list(HubListState.UNANSWERED).copy(devices = emptyList())
        compose.setContent { GroupnTheme { PeersTab(Loaded.Ready(list), status, "", {}, {}, {}, {}) } }

        compose.onNodeWithText("Its peers show once it answers.").assertExists()
        compose.onNodeWithText("No other peers yet.").assertDoesNotExist()
    }

    @Test
    fun aPeersPageCopiesEachAddressByName() {
        val list = TestDevices.list()
        val files = ServiceRecord("nas-04", "Files", ServiceProtocol.TCP, 445u, ServiceReach.REACHABLE, Level.LAN, null)
        compose.setContent {
            GroupnTheme { PeerDetailScreen(Devices.page(status, list, TestDevices.nas()), Loaded.Ready(ServiceList(listOf(files), null)), {}, {}) }
        }

        compose.onNodeWithText("Addresses").assertExists()
        compose.onNode(hasText("On office") and hasText("10.201.1.40") and hasText("Online · Through office")).assertExists()
        compose.onNodeWithContentDescription("Copy 10.201.1.40, On office").assertExists()
        compose.onNodeWithText("Services on home").assertExists()
        compose.onNodeWithContentDescription("Copy 10.201.0.24:445").assertExists()
    }

    @Test
    fun aRowWithNamesSetByHandReadsThemAfterItsOwn() {
        val opened = mutableListOf<String>()
        compose.setContent {
            GroupnTheme {
                PeersTab(Loaded.Ready(TestDevices.list()), status, "", {}, {}, { opened += it.name }, {}, names = TestDevices.names())
            }
        }

        compose.onNodeWithContentDescription(
            "nas-04, Also bank, files, 10.201.0.24 on home, 10.201.1.40 on office, Online, Computer",
        ).assert(hasText("Also bank, files")).performClick()
        assertEquals(listOf("nas-04"), opened)
        compose.onNode(hasText("build-01") and hasText("Also", substring = true)).assertDoesNotExist()
    }

    @Test
    fun aPeersPageHasItsNamesEachWithCopy() {
        val list = TestDevices.list()
        compose.setContent {
            GroupnTheme { PeerDetailScreen(Devices.page(status, list, TestDevices.nas(), TestDevices.names()), noServices, {}, {}) }
        }

        compose.onNodeWithText("Use them wherever you would type the address. They lead to 10.201.0.24.").assertExists()
        compose.onNode(hasText("nas-04") and hasText("Its own name")).assertExists()
        compose.onNode(hasText("bank") and hasText("Set by hand")).assertExists()
        compose.onNodeWithContentDescription("Copy bank").performScrollTo().performClick()
        compose.onNodeWithContentDescription("Copy bank").assert(hasStateDescription("Copied"))
        compose.onNodeWithContentDescription("Copy files").assert(hasStateDescription("Copied").not())
    }

    @Test
    fun withOneDnsProviderThePageSaysThatNoNameWorksAndOpensTheSettings() {
        var opened = 0
        val list = TestDevices.list()
        val page = Devices.page(status, list, TestDevices.nas(), TestDevices.names(hasDnsProvider = true))
        compose.setContent { GroupnTheme { PeerDetailScreen(page, noServices, {}, {}, openNetworkSettings = { opened++ }) } }

        compose.onNode(
            hasText("Names don't work on this phone now") and hasText("Private DNS is set to one provider", substring = true),
        ).assertExists()
        compose.onNodeWithContentDescription("Copy bank").assertDoesNotExist()
        compose.onNodeWithText("Open network settings").performScrollTo().performClick()
        assertEquals(1, opened)
    }

    @Test
    fun aDeviceOnAnotherHubSaysWhoseServicesShow() {
        val list = TestDevices.list()
        compose.setContent { GroupnTheme { PeerDetailScreen(Devices.page(status, list, list.devices.first()), noServices, {}, {}) } }

        compose.onNodeWithText("Services show for the selected hub, home.").assertExists()
        compose.onNodeWithText("Services on home").assertDoesNotExist()
    }
}
