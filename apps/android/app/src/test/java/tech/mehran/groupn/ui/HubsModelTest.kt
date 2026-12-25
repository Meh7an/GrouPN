package tech.mehran.groupn.ui

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import tech.mehran.groupn.core.HubsGateway
import tech.mehran.groupn.ui.SomeHubs.AGAIN
import tech.mehran.groupn.ui.SomeHubs.DOWN
import tech.mehran.groupn.ui.SomeHubs.ON
import tech.mehran.groupn.ui.SomeHubs.STARTING
import tech.mehran.groupn.ui.SomeHubs.hub
import tech.mehran.groupn.ui.SomeHubs.three
import uniffi.mobile_core.Connection
import uniffi.mobile_core.CoreException
import uniffi.mobile_core.HubImport
import uniffi.mobile_core.HubPreview
import uniffi.mobile_core.RuleList
import uniffi.mobile_core.RuleRecord
import uniffi.mobile_core.Selection
import uniffi.mobile_core.Status

class HubsModelTest {
    private val now: Background = { it() }

    private class FakeHubs : HubsGateway {
        val calls = mutableListOf<String>()
        var refusal: Exception? = null

        private fun call(text: String) {
            refusal?.let { throw it }
            calls += text
        }

        override fun previewHub(bundle: ByteArray) = HubPreview("id-office", "office", true)

        override fun importHub(bundle: ByteArray, selection: Selection, name: String?) = HubImport("id-office", "office", false, false)

        override fun connectHub(id: String) = call("connect $id")

        override fun disconnectHub(id: String) = call("disconnect $id")

        override fun selectHub(id: String) = call("select $id")

        override fun renameHub(id: String, name: String): String {
            call("rename $id $name")
            return name
        }

        override fun removeHub(id: String) = call("remove $id")

        override fun setLanDirect(on: Boolean) = call("local network $on")
    }

    private fun page(status: Status) = HubsModel(FakeHubs(), now).also { it.apply(status) }.page.value

    private fun via(hub: String, count: Int) = List(count) { RuleRecord(RuleList.ALWAYS, "site$it.example", true, false, false, "id-$hub") }

    @Test
    fun rowsKeepTheirSlotAndSayStateAndUse() {
        val rows = page(three(home = ON, office = ON)).rows(via("lab", 2))

        assertEquals(listOf("home", "office", "lab"), rows.map { it.name })
        assertEquals(
            listOf("Connected · selected", "Connected · LAN only", "Off · 2 rules still use it"),
            rows.map { it.stateLine },
        )
        assertEquals(listOf(null, HubAction.DISCONNECT, HubAction.CONNECT), rows.map { it.action })
        assertEquals("Disconnect office", rows[1].action?.name(rows[1].name))
        assertTrue(rows.all { it.note == null })
    }

    @Test
    fun aRowOnTheWayCanBeCancelledButNotTheSelectedOne() {
        val rows = page(three(home = STARTING, office = STARTING, lab = AGAIN)).rows(emptyList())

        assertEquals(listOf(null, HubAction.CANCEL, HubAction.DISCONNECT), rows.map { it.action })
        assertEquals("Reconnecting…", rows[2].stateLine)
    }

    @Test
    fun aHubSaysItIsBeingSelectedUntilTheCallEnds() {
        var call: (() -> Unit)? = null
        val gateway = FakeHubs()
        val model = HubsModel(gateway) { call = it }
        model.apply(three(home = DOWN, office = ON))
        fun row() = model.page.value.rows(emptyList())[1]

        model.select("id-office")
        assertTrue(row().isSelecting)
        assertEquals("Connected · selecting…", row().stateLine)

        gateway.refusal = CoreException.Failed("no answer")
        call?.invoke()
        assertFalse(row().isSelecting)
        assertEquals("Connected · LAN only", row().stateLine)
        assertEquals("no answer", row().note?.text)
    }

    @Test
    fun theSelectedHubOffCanBeConnected() {
        val row = page(three(home = Connection.Off)).rows(emptyList()).first()

        assertEquals("Off · selected", row.stateLine)
        assertEquals(HubAction.CONNECT, row.action)
    }

    @Test
    fun anUnreachableHubSaysWhatItsRulesDo() {
        val page = page(three(office = DOWN))

        assertEquals("1 of 3 connected · 1 can't be reached", page.summary)
        assertEquals(HubNote("GrouPN keeps trying.", false), page.rows(emptyList())[1].note)
        assertEquals(
            HubNote("GrouPN keeps trying. 1 rule that uses office is skipped until it answers.", false),
            page.rows(via("office", 1))[1].note,
        )
    }

    @Test
    fun anOffHubWhoseExitDoesNotAnswerSaysItsRulesAreSkipped() {
        val status = three()
        val page = page(status.copy(hubs = status.hubs.map { if (it.name == "lab") it.copy(exitUp = false) else it }))
        val row = page.rows(via("lab", 2))[2]

        assertEquals("Off", row.stateLine)
        assertEquals("GrouPN keeps trying. 2 rules that use lab are skipped until it answers.", row.note?.text)
    }

    @Test
    fun aHubOnAnothersNetworkSaysWhichOneIsInTheWay() {
        val gateway = FakeHubs()
        val model = HubsModel(gateway, now)
        val status = three()
        val clash = status.copy(hubs = status.hubs.map { if (it.name == "lab") it.copy(overlay = "10.201.0.0/16") else it })
        model.apply(clash)
        gateway.refusal = CoreException.Failed("its overlay is in use")

        model.connect("id-lab")

        val text = "lab and home both use 10.201.0.0/16. Disconnect home first, then connect lab."
        assertEquals(HubNote(text, true), model.page.value.rows(emptyList())[2].note)
        val free = clash.hubs.map { if (it.name == "lab") it else it.copy(connection = Connection.Off) }
        model.apply(clash.copy(hubs = free))
        assertNull("nothing is in the way any more", model.page.value.rows(emptyList())[2].note)
    }

    @Test
    fun aRefusedChangeShowsOnItsRowUntilTheNextOne() {
        val gateway = FakeHubs()
        val model = HubsModel(gateway, now)
        model.apply(three())
        gateway.refusal = CoreException.Failed("no answer")

        model.disconnect("id-office")
        assertEquals(HubNote("no answer", true), model.page.value.rows(emptyList())[1].note)
        assertFalse(model.page.value.busy)

        gateway.refusal = null
        model.select("id-office")
        model.select("id-home")
        assertNull(model.page.value.rows(emptyList())[1].note)
        assertEquals("the selected hub is not selected again", listOf("select id-office"), gateway.calls)
    }

    @Test
    fun oneChangeRunsAtATime() {
        val gateway = FakeHubs()
        val waiting = mutableListOf<() -> Unit>()
        val model = HubsModel(gateway) { waiting += it }
        model.apply(three())

        model.disconnect("id-office")
        model.connect("id-lab")
        waiting.forEach { it() }

        assertEquals(listOf("disconnect id-office"), gateway.calls)
    }

    @Test
    fun aNameIsCheckedWithOneThatWouldDo() {
        assertNull(Hubs.nameProblem(" Head-Office "))
        assertEquals("Enter a name.", Hubs.nameProblem("  "))
        assertEquals("A name can't contain spaces. Try head-office.", Hubs.nameProblem("Head  office"))
        assertEquals("Use only letters, digits and hyphens. Try b-ro.", Hubs.nameProblem("b\u00fcro"))
        assertEquals("Use only letters, digits and hyphens.", Hubs.nameProblem("***"))
        assertEquals("A name can't start or end with a hyphen. Try office.", Hubs.nameProblem("-office-"))
        assertTrue(Hubs.nameProblem("a".repeat(64))!!.startsWith("Use at most 63 characters."))
    }

    @Test
    fun aRefusedNameStaysInTheDialogAndASavedOneClosesIt() {
        val gateway = FakeHubs()
        val model = HubsModel(gateway, now)
        model.apply(three())
        model.openRename("id-office")
        assertFalse("the name is unchanged", model.page.value.rename!!.canSave)

        model.typeName("work")
        gateway.refusal = CoreException.Invalid("not now")
        model.saveName()
        assertEquals("not now", model.page.value.rename?.error)
        assertNull(model.page.value.failure)

        gateway.refusal = null
        model.saveName()
        assertNull(model.page.value.rename)
        assertEquals(listOf("rename id-office work"), gateway.calls)
    }

    @Test
    fun removingAsksFirstAndNeverTheSelectedHub() {
        val gateway = FakeHubs()
        val model = HubsModel(gateway, now)
        model.apply(three())

        model.openRemove("id-home")
        assertNull(model.page.value.removing)
        model.openRemove("id-office")
        assertTrue(gateway.calls.isEmpty())
        model.confirmRemove()

        assertEquals(listOf("remove id-office"), gateway.calls)
        assertNull(model.page.value.removing)
    }

    @Test
    fun aHubThatIsGoneTakesItsDialogWithIt() {
        val model = HubsModel(FakeHubs(), now)
        model.apply(three())
        model.openRename("id-lab")

        model.apply(SomeHubs.status(hub("home", 0, ON, selected = true)))

        assertNull(model.page.value.rename)
        assertEquals("1 of 1 connected", model.page.value.summary)
    }

    @Test
    fun thePageIsFullAtTheCoresLimit() {
        assertFalse(page(three()).isFull)
        assertTrue(page(three().copy(maxHubs = 3u)).isFull)
    }

    @Test
    fun aRulesHubIsWhatItDoesForTheRule() {
        val hubs = three(office = DOWN).hubs

        assertEquals(RuleHub.Through("home"), Hubs.ruleHub(hubs, "id-home"))
        assertEquals(RuleHub.Skipped("office"), Hubs.ruleHub(hubs, "id-office"))
        assertEquals(RuleHub.OffButUsed("lab"), Hubs.ruleHub(hubs, "id-lab"))
        assertEquals(RuleHub.Removed, Hubs.ruleHub(hubs, "id-gone"))
    }

    @Test
    fun networksOverlapWhenOneHoldsTheOther() {
        assertTrue(Hubs.overlap("10.66.0.0/24", "10.66.0.0/24"))
        assertTrue(Hubs.overlap("10.66.0.0/16", "10.66.7.0/24"))
        assertFalse(Hubs.overlap("10.66.0.0/24", "10.67.0.0/24"))
        assertFalse(Hubs.overlap("nonsense", "10.67.0.0/24"))
    }
}
