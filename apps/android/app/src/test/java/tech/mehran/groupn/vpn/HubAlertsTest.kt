package tech.mehran.groupn.vpn

import android.app.NotificationManager
import android.service.quicksettings.Tile
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import tech.mehran.groupn.ui.AppModelTest
import tech.mehran.groupn.ui.SomeHubs
import tech.mehran.groupn.ui.SomeHubs.AGAIN
import tech.mehran.groupn.ui.SomeHubs.DOWN
import tech.mehran.groupn.ui.SomeHubs.ON
import tech.mehran.groupn.ui.SomeHubs.hub
import tech.mehran.groupn.ui.SomeHubs.three
import uniffi.mobile_core.Connection
import uniffi.mobile_core.RouteState
import uniffi.mobile_core.Routes

/** What the alerts, the running notification and the tile say with several hubs. */
class HubAlertsTest {
    private val through = Routes(RouteState.THROUGH, RouteState.THROUGH, null, null)

    @Test
    fun theAlertsAreSilentAndStayOffWhereTheUserHadThemOff() {
        val silent = NotificationManager.IMPORTANCE_LOW

        listOf(null, silent, NotificationManager.IMPORTANCE_DEFAULT, NotificationManager.IMPORTANCE_HIGH).forEach { before ->
            assertEquals("$before", silent, Notifications.alertsImportance(before))
        }
        listOf(NotificationManager.IMPORTANCE_NONE, NotificationManager.IMPORTANCE_MIN).forEach { before ->
            assertEquals("$before", before, Notifications.alertsImportance(before))
        }
    }

    @Test
    fun anOutageIsToldOnceAndEndedOnce() {
        val alerts = HubAlerts()
        fun next(status: uniffi.mobile_core.Status) = alerts.next(status.hubs).map { it.name to it.change }

        assertTrue(next(three()).isEmpty())
        assertEquals(listOf("office" to HubChange.DOWN), next(three(office = DOWN)))
        assertTrue(next(three(office = DOWN)).isEmpty())
        assertTrue(next(three(office = AGAIN)).isEmpty())
        assertEquals(listOf("office" to HubChange.BACK), next(three()))
        assertTrue(next(three()).isEmpty())
    }

    @Test
    fun theSelectedHubHasNoAlertHereAndAnOffOrRemovedOneTakesItsAlertAway() {
        val alerts = HubAlerts()
        assertTrue(alerts.next(three(home = DOWN).hubs).isEmpty())

        alerts.next(three(office = DOWN).hubs)
        assertEquals(listOf(HubChange.GONE), alerts.next(three(office = Connection.Off).hubs).map { it.change })
        alerts.next(three(office = DOWN).hubs)
        assertEquals(listOf(HubChange.GONE), alerts.next(three().hubs.take(1)).map { it.change })
        alerts.next(three(office = DOWN).hubs)
        val selected = SomeHubs.status(hub("home", 0, ON), hub("office", 1, DOWN, selected = true))
        assertEquals(listOf(HubChange.GONE), alerts.next(selected.hubs).map { it.change })
    }

    @Test
    fun anAlertSaysWhatStaysAndWhatTheRulesDo() {
        val down = HubAlert("id-office", "office", HubChange.DOWN)
        val back = down.copy(change = HubChange.BACK)

        assertEquals(
            "office can't be reached" to "home stays connected. 1 rule that uses office is skipped until it answers.",
            HubAlerts.text(down, "home", 1),
        )
        assertEquals("office can't be reached" to "GrouPN keeps trying.", HubAlerts.text(down, null, 0))
        assertEquals("office is back" to "1 rule uses office again.", HubAlerts.text(back, "home", 1))
        assertEquals("office is back" to "Its LAN can be reached again.", HubAlerts.text(back, "home", 0))
    }

    @Test
    fun theNotificationNamesTheSelectedHubThenTheOthers() {
        assertEquals(
            RunningLook("Connected to home · Full", "LAN on home and office, internet through REALITY", "Disconnect home", stops = true),
            Notifications.look(three().copy(routes = through), paused = false),
        )
        assertEquals(
            RunningLook("home is off", "office stays connected", "Connect home", stops = false),
            Notifications.look(three(home = Connection.Off), paused = false),
        )
        assertEquals("Turn off", Notifications.look(three(home = Connection.Off), paused = true).button)
    }

    @Test
    fun theNotificationWithOneHubNamesNone() {
        val status = SomeHubs.status(hub("home", 0, ON, selected = true)).copy(routes = through)

        assertEquals(RunningLook("Connected", "LAN · through the VPN", "Disconnect", stops = true), Notifications.look(status, false))
        assertEquals(RunningLook("Starting…", "", null, stops = false), Notifications.look(null, false))
    }

    @Test
    fun theTileIsTheSelectedHubs() {
        fun look(status: uniffi.mobile_core.Status) = GroupnTileService.look(status, paused = false, needsConsent = false)

        assertEquals(TileLook(Tile.STATE_ACTIVE, "home · Full", false), look(three()))
        assertEquals(TileLook(Tile.STATE_INACTIVE, "home off · office on", false), look(three(home = Connection.Off)))
        assertEquals("home off", look(three(home = Connection.Off, office = DOWN)).subtitle)
        assertEquals("Off", look(AppModelTest.status(SomeHubs.FULL)).subtitle)
    }
}
