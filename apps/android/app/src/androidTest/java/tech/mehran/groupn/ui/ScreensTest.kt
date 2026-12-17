package tech.mehran.groupn.ui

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
import uniffi.mobile_core.Profile
import uniffi.mobile_core.RouteState
import uniffi.mobile_core.Routes
import uniffi.mobile_core.Selection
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
        compose.setContent {
            GroupnTheme {
                StatusScreen(
                    status,
                    StatusText.of(status) { "09:14" },
                    null,
                    toggle = { toggled = true },
                    pick = {},
                    openImport = {},
                    openSettings = {},
                )
            }
        }

        compose.onNodeWithText("Connected").assertExists()
        compose.onNodeWithContentDescription(
            "Routes now: LAN · through the VPN; Internet · through REALITY",
        ).assertExists()
        compose.onNodeWithText("Disconnect").performClick()
        assertTrue(toggled)
    }
}
