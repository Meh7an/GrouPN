package tech.mehran.groupn.ui

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import uniffi.mobile_core.Connection
import uniffi.mobile_core.ExitRoute
import uniffi.mobile_core.Profile
import uniffi.mobile_core.RouteState
import uniffi.mobile_core.Routes
import uniffi.mobile_core.Selection

class StatusTextTest {
    private val full = Selection(Profile.FULL, ExitRoute.REALITY)
    private val clock: (Long) -> String = { "09:14" }

    @Test
    fun connectedShowsTheProfileTimeAndRoutes() {
        val status = AppModelTest.status(full).copy(
            connection = Connection.Connected(full, 1_800_000_000),
            routes = Routes(RouteState.THROUGH, RouteState.THROUGH, null, RouteState.DIRECT),
            neverRules = 2u,
        )

        val text = StatusText.of(status, clock)

        assertEquals(HeroKind.CONNECTED, text.kind)
        assertEquals("Connected", text.title)
        assertEquals("Full profile · since 09:14", text.subtitle)
        assertEquals("Disconnect", text.button)
        assertEquals(
            listOf("LAN · through the VPN", "Internet · through REALITY", "2 never rules · direct"),
            text.routes.map { it.label },
        )
        assertEquals(LineStyle.DIRECT, text.routes.last().style)
        assertEquals("2 never rules direct", text.rulesLine)
        assertTrue(text.stops)
    }

    @Test
    fun offWithAlwaysRulesKeepsTheNarrowVpn() {
        val status = AppModelTest.status(full).copy(alwaysRules = 3u, servicesKept = 1u)

        val text = StatusText.of(status, clock)

        assertEquals(HeroKind.OFF_RULES, text.kind)
        assertEquals("Off · 4 rules active", text.title)
        assertEquals(
            listOf("3 always rules · through REALITY", "1 kept service · through the VPN", "Everything else · direct"),
            text.routes.map { it.label },
        )
        assertFalse(text.stops)
    }

    @Test
    fun downMarksTheUnreachableAndBypassedLines() {
        val status = AppModelTest.status(full).copy(
            connection = Connection.Down(full, 1_800_000_000),
            routes = Routes(RouteState.UNREACHABLE, RouteState.WAITING, RouteState.BYPASSED, null),
            alwaysRules = 3u,
        )

        val text = StatusText.of(status, clock)

        assertEquals("VPN down", text.title)
        assertEquals(
            listOf(LineStyle.UNREACHABLE, LineStyle.PENDING, LineStyle.BYPASSED),
            text.routes.map { it.style },
        )
        assertEquals("3 always rules · direct for now", text.routes.last().label)
    }

    @Test
    fun offWithNothingIsFullyOff() {
        val text = StatusText.of(AppModelTest.status(null), clock)

        assertEquals("Off", text.title)
        assertEquals("No rules", text.rulesLine)
        assertEquals(listOf("Everything · direct"), text.routes.map { it.label })
    }
}
