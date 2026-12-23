package tech.mehran.groupn.ui

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import tech.mehran.groupn.Strings
import tech.mehran.groupn.ui.SomeHubs.DOWN
import tech.mehran.groupn.ui.SomeHubs.three
import uniffi.mobile_core.RuleList
import uniffi.mobile_core.RuleRecord

/** The rows and the sheet of the domain, address and port rules. */
class RulesModelTest {
    private val now: Background = { it() }
    private val several = three(office = DOWN).hubs
    private val one = several.take(1)

    private fun rule(value: String, list: RuleList = RuleList.ALWAYS, subdomains: Boolean = false, hub: String? = null) =
        RuleRecord(list, value, subdomains, false, false, hub?.let { "id-$it" })

    private fun row(rule: RuleRecord, hubs: List<uniffi.mobile_core.HubRecord> = several, among: List<RuleRecord> = emptyList()) =
        RulesModel.row(rule, among, hubs)

    @Test
    fun withOneHubARowSaysNothingOfIt() {
        assertEquals("And subdomains", row(rule("example.com", subdomains = true), one).detail)
        assertEquals("This name only", row(rule("example.com", hub = "home"), one).detail)
        assertEquals("Address range", row(rule("203.0.113.0/24"), one).detail)
        assertEquals("Address", row(rule("203.0.113.7"), one).detail)
        assertEquals("Ports", row(rule("tcp/443"), one).detail)
    }

    @Test
    fun withSeveralHubsAnAlwaysRowNamesItsHubAndAProblem() {
        assertEquals("Selected hub", row(rule("example.com", subdomains = true)).detail)
        assertEquals("This name only, selected hub", row(rule("example.com")).detail)
        assertEquals("Address range", row(rule("203.0.113.0/24", RuleList.NEVER)).detail)

        val used = row(rule("wiki.example.org", subdomains = true, hub = "lab"))
        assertEquals("Through lab", used.detail)
        assertEquals(RuleProblem("lab is off, still used for this rule", false), used.problem)

        val skipped = row(rule("udp/50000-65535", hub = "office"))
        assertEquals("Ports, through office", skipped.detail)
        assertEquals(RuleProblem("Skipped: office can't be reached", true), skipped.problem)
    }

    @Test
    fun aRemovedHubsRuleIsInactiveEvenWithOneHubLeft() {
        listOf(one, several).forEach { hubs ->
            val row = row(rule("203.0.113.0/24", hub = "gone"), hubs)
            assertEquals("Address range", row.detail)
            assertEquals("Inactive: its hub was removed", row.problem?.text)
            assertTrue(row.isInactive)
        }
    }

    @Test
    fun aNarrowerRuleOverridesABroaderOneOfTheOtherList() {
        fun wins(value: String, broader: String) =
            RulesModel.overrides(rule(value), rule(broader, RuleList.NEVER, subdomains = true))

        assertTrue(wins("media.example.com", "example.com"))
        assertFalse(wins("notexample.com", "example.com"))
        assertTrue(wins("203.0.113.7", "203.0.113.0/24"))
        assertTrue(wins("203.0.113.0/28", "203.0.113.0/24"))
        assertFalse(wins("203.0.113.0/24", "203.0.113.0/28"))
        assertTrue(wins("tcp/443", "tcp/400-500"))
        assertFalse(wins("udp/443", "tcp/400-500"))
        assertFalse(wins("tcp/400-500", "tcp/400-500"))

        val never = rule("media.example.com", RuleList.NEVER, subdomains = true)
        val always = rule("example.com", subdomains = true)
        assertEquals("Overrides example.com", row(never, among = listOf(always, never)).detail)
    }

    @Test
    fun throughOffersTheSelectedHubThenEachHub() {
        val options = RulesModel.throughOptions(three().hubs, null)

        assertEquals(listOf("Selected hub (home now)", "home", "office", "lab (off)"), options.map { it.label })
        assertEquals(listOf(null, "id-home", "id-office", "id-lab"), options.map { it.hub })
        assertNull(options[0].note)
        assertEquals("If office can't be reached, GrouPN skips this rule.", options[2].note)
        assertEquals("lab is off. GrouPN still uses it for this rule, without joining its LAN.", options[3].note)
        assertTrue(RulesModel.throughOptions(one, null).isEmpty())
        assertEquals(Strings.REMOVED_HUB, RulesModel.throughOptions(one, "id-gone").last().label)
    }

    @Test
    fun aNeverRuleOffersNoHubAndSendsNone() {
        val gateway = FeaturesTest.FakeNetwork()
        val model = RulesModel(gateway, now)
        model.openForm()
        model.edit { it.copy(value = " tcp/443 ", hub = "id-office") }
        assertEquals(4, model.form.value!!.through(several).size)

        model.edit { it.copy(list = RuleList.NEVER) }
        assertTrue(model.form.value!!.through(several).isEmpty())
        model.saveForm()

        assertNull(model.form.value)
        assertEquals(RuleRecord(RuleList.NEVER, "tcp/443", false, false), gateway.rules.single())
    }

    @Test
    fun editingChangesTheRuleInItsPlace() {
        val gateway = FeaturesTest.FakeNetwork()
        gateway.rules = listOf(rule("example.com", subdomains = true), rule("tcp/443", hub = "gone"))
        val model = RulesModel(gateway, now)

        model.openForm(gateway.rules[1])
        assertEquals("a removed hub stays picked", "id-gone", model.form.value!!.hub)
        model.edit { it.copy(value = "tcp/8443", hub = "id-office") }
        model.saveForm()
        assertEquals(rule("tcp/8443", hub = "office"), gateway.rules[1])

        model.move(gateway.rules[1])
        assertEquals(rule("tcp/8443", RuleList.NEVER), gateway.rules[1])
        assertEquals(gateway.rules, model.rules.value)
    }

    @Test
    fun aRefusedRuleStaysOpenWithTheReasonUntilItIsEdited() {
        val gateway = FeaturesTest.FakeNetwork()
        gateway.rules = listOf(rule("example.com", subdomains = true))
        val model = RulesModel(gateway, now)
        model.openForm()
        assertFalse(model.form.value!!.canSave)

        model.edit { it.copy(value = " example.com ") }
        model.saveForm()
        assertEquals("example.com is in a list already", model.form.value?.error)
        assertTrue(model.form.value!!.canSave)

        model.edit { it.copy(value = "example.org") }
        assertNull(model.form.value?.error)
        model.saveForm()
        assertNull(model.form.value)
        assertEquals(2, model.rules.value.size)
    }

    @Test
    fun anImportSaysWhichAppRulesLostTheirHub() {
        assertEquals("Imported 1 always and 2 never rules", Strings.imported(1, 2, 0))
        assertEquals(
            "Imported 1 always and 0 never rules; skipped 3 lines. 1 app rule was added without its hub.",
            Strings.imported(1, 0, 3, 1),
        )
    }
}
