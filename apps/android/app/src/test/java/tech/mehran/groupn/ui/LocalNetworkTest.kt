package tech.mehran.groupn.ui

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import tech.mehran.groupn.Strings
import tech.mehran.groupn.core.HubsGateway
import tech.mehran.groupn.ui.SomeHubs.AGAIN
import tech.mehran.groupn.ui.SomeHubs.DOWN
import tech.mehran.groupn.ui.SomeHubs.ON
import tech.mehran.groupn.ui.SomeHubs.STARTING
import tech.mehran.groupn.ui.SomeHubs.hub
import uniffi.mobile_core.Connection
import uniffi.mobile_core.CoreException
import uniffi.mobile_core.DeviceAddressRecord
import uniffi.mobile_core.ExitRoute
import uniffi.mobile_core.HubImport
import uniffi.mobile_core.HubPreview
import uniffi.mobile_core.HubRecord
import uniffi.mobile_core.LanDirectOffer
import uniffi.mobile_core.Profile
import uniffi.mobile_core.Selection

class LocalNetworkTest {
    private class FakeHubs(private val refusal: Exception? = null) : HubsGateway {
        val set = mutableListOf<Boolean>()

        override fun previewHub(bundle: ByteArray) = HubPreview("id-office", "office", true)

        override fun importHub(bundle: ByteArray, selection: Selection, name: String?) = HubImport("id-office", "office", false, false)

        override fun connectHub(id: String) = Unit

        override fun disconnectHub(id: String) = Unit

        override fun selectHub(id: String) = Unit

        override fun renameHub(id: String, name: String) = name

        override fun removeHub(id: String) = Unit

        override fun setLanDirect(on: Boolean) {
            set += on
            refusal?.let { throw it }
        }
    }

    private fun place(hub: String, address: String, online: Boolean? = true) =
        DeviceAddressRecord("id-$hub", "nas-04", address, online, null, emptyList())

    private val home = hub("home", 0, ON, selected = true)

    @Test
    fun anAddressIsLocalOnItsOwnHubWhileTheListHasItOnlineThere() {
        val status = SomeHubs.status(
            home.copy(directPeers = listOf("10.201.0.24")),
            hub("office", 1, ON).copy(directPeers = listOf("10.201.1.24")),
        )

        listOf(place("home", "10.201.0.24"), place("office", "10.201.1.24")).forEach {
            assertTrue(LocalNetwork.isLocal(status, it))
            assertEquals("Local network, encrypted", LocalNetwork.path(status, it))
        }
        listOf(place("home", "10.201.0.22"), place("home", "10.201.0.24", online = false), place("home", "10.201.0.24", online = null)).forEach {
            assertFalse(LocalNetwork.isLocal(status, it))
            assertEquals("Through home", LocalNetwork.path(status, it))
        }
        assertNull(LocalNetwork.path(null, place("home", "10.201.0.24")))
    }

    @Test
    fun aPeersLineWrapsOnlyAfterASeparator() {
        val line = Strings.peerLine("10.66.0.24", "Online", "Computer", local = true)

        assertEquals("10.66.0.24 · Online · Computer · Local network", line.split(Regex("[\\s\\u00A0]")).joinToString(" "))
        val pieces = line.split(' ')
        assertEquals(4, pieces.size)
        assertTrue(pieces.dropLast(1).all { it.endsWith("·") })
        assertFalse("Local" in Strings.peerLine("10.66.0.24", "Online", "Computer", local = false))
    }

    @Test
    fun eachHubThatDoesNotTakePartHasALine() {
        val status = SomeHubs.status(
            hub("office", 1, ON).copy(lanDirect = LanDirectOffer.TOO_OLD),
            home.copy(lanDirect = LanDirectOffer.TURNED_OFF),
            hub("lab", 2).copy(lanDirect = LanDirectOffer.OFFERED),
        )

        assertEquals(
            listOf(
                LocalNetworkNote("home has this turned off", "Its devices reach each other through home."),
                LocalNetworkNote("office needs a newer version", "Until then its devices reach each other through office."),
            ),
            LocalNetwork.notes(status, LocalNetworkAccess.ALLOWED, on = true),
        )
        assertEquals("the switch is off", emptyList<LocalNetworkNote>(), LocalNetwork.notes(status, LocalNetworkAccess.ALLOWED, on = false))
    }

    @Test
    fun whatStopsThisPhoneIsSaidOnceAndThePermissionBeforeTheRest() {
        val blocked = SomeHubs.status(home.copy(lanDirectProblem = "Because."), hub("office", 1, ON).copy(lanDirectProblem = "Because."))

        assertEquals(
            listOf(LocalNetworkNote("This device can't use the local network now", "Because.")),
            LocalNetwork.notes(blocked, LocalNetworkAccess.ALLOWED, on = true),
        )
        assertEquals(emptyList<LocalNetworkNote>(), LocalNetwork.notes(blocked, LocalNetworkAccess.ALLOWED, on = false))
    }

    @Test
    fun settingsNamesWhatIsMissingWithoutThePermissionWhereverTheSwitchIs() {
        val status = SomeHubs.status(home.copy(lanDirect = LanDirectOffer.TURNED_OFF))
        fun said(access: LocalNetworkAccess, on: Boolean) = LocalNetwork.notes(status, access, on).first().also { assertEquals(REFUSED, it.title) }.body

        assertEquals(
            "Until you allow it, this phone gets no peers, services or names, and traffic between your devices goes through the hub.",
            said(LocalNetworkAccess.ASK, on = true),
        )
        assertEquals("Until you allow it, this phone gets no peers, services or names.", said(LocalNetworkAccess.ASK, on = false))
        assertEquals(
            "Allow it for GrouPN in Android's settings. Until then, this phone gets no peers, services or names, and traffic " +
                "between your devices goes through the hub.",
            said(LocalNetworkAccess.SETTINGS, on = true),
        )
        assertEquals("home's own line stays", 2, LocalNetwork.notes(status, LocalNetworkAccess.ASK, on = true).size)
        assertEquals(1, LocalNetwork.notes(status, LocalNetworkAccess.ASK, on = false).size)
    }

    @Test
    fun aMissingPermissionStandsInPlaceOfThePeersOnlyWhileAHubsLanIsUsed() {
        val internet = Connection.Connected(Selection(Profile.INTERNET, ExitRoute.REALITY), 1_800_000_000)
        fun peers(vararg hubs: HubRecord) = LocalNetwork.inPlaceOfPeers(hubs.toList(), LocalNetworkAccess.ASK)
        val office = hub("office", 1, ON)

        assertEquals(
            LocalNetworkNote(
                REFUSED,
                "Your hub's address counts as local too. Until you allow access, this phone gets no peers, services or names. " +
                    "The VPN itself works.",
            ),
            peers(home, hub("office", 1)),
        )
        assertEquals(
            "Your hubs' addresses count as local too. Allow access for GrouPN in Android's settings. Until then, this phone " +
                "gets no peers, services or names. The VPN itself works.",
            LocalNetwork.inPlaceOfPeers(listOf(home, office), LocalNetworkAccess.SETTINGS)?.body,
        )
        assertNull(LocalNetwork.inPlaceOfPeers(listOf(home, office), LocalNetworkAccess.ALLOWED))
        listOf(Connection.Off, STARTING, AGAIN, DOWN, internet).forEach { assertNull(peers(home.copy(connection = it))) }

        val away = home.copy(connection = internet)
        assertEquals(REFUSED, peers(away, office)?.title)
        assertNull("the services are home's", LocalNetwork.inPlaceOfServices(listOf(away, office), LocalNetworkAccess.ASK))
        assertEquals(REFUSED, LocalNetwork.inPlaceOfServices(listOf(home, office), LocalNetworkAccess.ASK)?.title)
    }

    @Test
    fun theSwitchAsksOnceAtATimeAndSaysWhyItFailed() {
        val waiting = mutableListOf<() -> Unit>()
        val gateway = FakeHubs(CoreException.Failed("no"))
        val model = LocalNetworkModel(gateway) { waiting += it }

        model.set(false)
        model.set(true)
        assertEquals(false, model.pending.value)
        assertEquals(1, waiting.size)
        waiting.single()()

        assertEquals(listOf(false), gateway.set)
        assertNull(model.pending.value)
        assertEquals("no", model.error.value)
        model.set(false)
        assertNull(model.error.value)
    }

    private companion object {
        const val REFUSED = "Android doesn't let GrouPN use your local network"
    }
}
