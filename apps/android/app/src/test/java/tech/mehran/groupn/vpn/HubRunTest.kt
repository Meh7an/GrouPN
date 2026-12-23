package tech.mehran.groupn.vpn

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import tech.mehran.groupn.ui.AppModelTest
import uniffi.mobile_core.Connection
import uniffi.mobile_core.ExitRoute
import uniffi.mobile_core.HubRecord
import uniffi.mobile_core.Profile
import uniffi.mobile_core.Selection

class HubRunTest {
    private val full = Selection(Profile.FULL, ExitRoute.REALITY)
    private val homeOnly = NetworkChoice(onlyChosen = true, wifi = setOf("Home Wi-Fi"), mobile = false)
    private val home = NetworkNow.Wifi("Home Wi-Fi")

    private fun hub(name: String, selected: Boolean, connection: Connection, refused: String? = null) =
        HubRecord(name, name, "10.66.0.0/24", "10.66.0.24", 0u, selected, connection, refused, null)

    private fun status(vararg hubs: HubRecord) = AppModelTest.status(full).copy(hubs = hubs.toList())

    @Test
    fun everyHubGoesOffOnANetworkNotChosenAndReturnsOnAChosenOne() {
        fun step(now: NetworkNow, held: Boolean, waits: Boolean = true) = HubRun.step(now, homeOnly, waits, held)

        assertEquals(NetworkStep.HOLD, step(NetworkNow.Mobile, held = false))
        assertEquals(NetworkStep.STAY, step(NetworkNow.Mobile, held = true))
        assertEquals(NetworkStep.STAY, step(NetworkNow.None, held = true))
        assertEquals(NetworkStep.RETURN, step(home, held = true))
        assertEquals(NetworkStep.STAY, step(home, held = false))
        assertEquals(NetworkStep.STAY, step(NetworkNow.Mobile, held = false, waits = false))
    }

    @Test
    fun androidStartsTheSelectedHubUnlessOnlyAnotherWasLeftOn() {
        assertTrue(HubRun.startsOthersOnly(wanted = false, othersOn = true))
        assertFalse(HubRun.startsOthersOnly(wanted = true, othersOn = true))
        assertFalse(HubRun.startsOthersOnly(wanted = false, othersOn = false))
    }

    @Test
    fun aProcessThatRunsAgainBringsBackWhatTheUserLeftOn() {
        assertEquals(Restart.HUBS, HubRun.restart(wanted = true, othersOn = false, narrow = false))
        assertEquals(Restart.HUBS, HubRun.restart(wanted = false, othersOn = true, narrow = true))
        assertEquals(Restart.NARROW, HubRun.restart(wanted = false, othersOn = false, narrow = true))
        assertEquals(Restart.NONE, HubRun.restart(wanted = false, othersOn = false, narrow = false))
    }

    @Test
    fun onlyAHubBesideTheSelectedOneCountsAsAnother() {
        val on = Connection.Connected(full, 1_800_000_000)

        assertFalse(HubRun.othersRun(null))
        assertFalse(HubRun.othersRun(status(hub("home", true, on), hub("work", false, Connection.Off))))
        assertTrue(HubRun.othersRun(status(hub("home", true, Connection.Off), hub("work", false, on))))
    }

    @Test
    fun aHubRefusedForItsOverlayStillRuns() {
        val refused = hub("work", false, Connection.Off, refused = "its overlay is in use")

        assertTrue(HubRun.othersRun(status(hub("home", true, Connection.Off), refused)))
    }
}
