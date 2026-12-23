package tech.mehran.groupn.ui

import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.update
import tech.mehran.groupn.Strings
import tech.mehran.groupn.core.NetworkGateway
import uniffi.mobile_core.HubRecord
import uniffi.mobile_core.RuleList
import uniffi.mobile_core.RuleRecord

/** The Rules tab's chips. */
enum class RuleFilter { ALL, ALWAYS, NEVER, APPS }

/** Which applications use the VPN: VpnService takes one list (M4.0's 4a). */
enum class AppMode(val list: RuleList) {
    /** Every app but the chosen ones: the *never* list. */
    ALL_EXCEPT(RuleList.NEVER),

    /** Only the chosen ones, and GrouPN itself: the *always* list. */
    ONLY_THESE(RuleList.ALWAYS),
}

/** What a rule's value names, as the core reads it. */
enum class RuleKind(val text: String) {
    DOMAIN(Strings.AND_SUBDOMAINS),
    ADDRESS(Strings.RULE_ADDRESS),
    RANGE(Strings.RULE_RANGE),
    PORTS(Strings.RULE_PORTS),
    ;

    companion object {
        /** The kind `value` is written as; the core has the last word on whether it is valid. */
        fun of(value: String): RuleKind {
            val text = value.trim()
            val start = text.substringBefore('/', "")
            return when {
                start.equals("tcp", ignoreCase = true) || start.equals("udp", ignoreCase = true) -> PORTS
                '/' in text -> RANGE
                text.isNotEmpty() && text.all { it in '0'..'9' || it == '.' } -> ADDRESS
                else -> DOMAIN
            }
        }
    }
}

/** The line under a rule whose hub does not simply carry it; a warning while the rule is skipped. */
data class RuleProblem(val text: String, val isWarning: Boolean)

/** A domain, address or port rule as its row shows it. */
data class RuleRow(
    val rule: RuleRecord,
    /** "Overrides example.com", "Ports, through office". */
    val detail: String,
    val problem: RuleProblem?,
    /** The rule's hub was removed, so the rule does nothing: its tag is drawn faint. */
    val isInactive: Boolean,
) {
    val isAlways: Boolean get() = rule.list == RuleList.ALWAYS
}

/** One hub the Through field offers; the first, with no id, is whichever hub is selected. */
data class ThroughOption(val hub: String?, val label: String, val note: String?)

/** The rule sheet: a new rule, or `editing` as it will be. */
data class RuleForm(
    val editing: RuleRecord? = null,
    val value: String = editing?.value.orEmpty(),
    val subdomains: Boolean = editing == null || editing.subdomains || RuleKind.of(editing.value) != RuleKind.DOMAIN,
    val list: RuleList = editing?.list ?: RuleList.ALWAYS,
    /** The hub picked under Through; null for whichever is selected. */
    val hub: String? = editing?.hub,
    val saving: Boolean = false,
    val error: String? = null,
) {
    val kind: RuleKind get() = RuleKind.of(value)

    val canSave: Boolean get() = !saving && value.isNotBlank()

    /** What Through offers; empty where there is nothing to pick. A *never* rule uses no hub. */
    fun through(hubs: List<HubRecord>): List<ThroughOption> =
        if (list == RuleList.NEVER) emptyList() else RulesModel.throughOptions(hubs, editing?.hub)
}

/** The Rules tab, the rule sheet, the app mode and the rules file. */
class RulesModel(private val gateway: NetworkGateway, private val background: Background) {
    private val rulesFlow = MutableStateFlow<List<RuleRecord>>(emptyList())
    val rules: StateFlow<List<RuleRecord>> = rulesFlow

    private val filterFlow = MutableStateFlow(RuleFilter.ALL)
    val filter: StateFlow<RuleFilter> = filterFlow

    private val modeFlow = MutableStateFlow(AppMode.ALL_EXCEPT)
    val mode: StateFlow<AppMode> = modeFlow

    private val pendingModeFlow = MutableStateFlow<AppMode?>(null)

    /** A mode switch waiting for the user to confirm that the chosen apps go. */
    val pendingMode: StateFlow<AppMode?> = pendingModeFlow

    private val formFlow = MutableStateFlow<RuleForm?>(null)

    /** The rule sheet while it is open. */
    val form: StateFlow<RuleForm?> = formFlow

    private val messageFlow = MutableStateFlow<String?>(null)
    val message: StateFlow<String?> = messageFlow

    fun refresh() = background { load() }

    fun show(filter: RuleFilter) {
        filterFlow.value = filter
    }

    /** Opens the sheet for a new rule, or to edit `rule`. */
    fun openForm(rule: RuleRecord? = null) {
        formFlow.value = RuleForm(rule)
    }

    /** Takes what the user changed in the sheet; the last refusal goes. */
    fun edit(change: (RuleForm) -> RuleForm) = formFlow.update { it?.let(change)?.copy(error = null) }

    fun closeForm() {
        formFlow.value = null
    }

    /** Adds the rule or changes the one edited; one the core refuses stays open with the reason. */
    fun saveForm() {
        val form = formFlow.value?.takeIf { it.canSave } ?: return
        formFlow.value = form.copy(saving = true, error = null)
        val value = form.value.trim()
        val subdomains = form.subdomains && form.kind == RuleKind.DOMAIN
        val hub = form.hub.takeIf { form.list == RuleList.ALWAYS }
        background {
            try {
                val editing = form.editing
                if (editing == null) {
                    gateway.addRule(form.list, value, subdomains, hub)
                } else {
                    gateway.updateRule(editing, form.list, value, subdomains, hub)
                }
                formFlow.value = null
            } catch (error: Exception) {
                formFlow.update { it?.copy(saving = false, error = failure(error).message) }
            }
            runCatching { load() }
        }
    }

    /** Moves a rule to the other list; there it names no hub. */
    fun move(rule: RuleRecord) = change { gateway.updateRule(rule, other(rule.list), rule.value, rule.subdomains, null) }

    fun remove(rule: RuleRecord) = change { gateway.removeRule(rule) }

    /** The app picker's Save: these packages, in the mode shown. */
    fun saveApps(packages: List<String>) = change { gateway.setApps(modeFlow.value.list, packages) }

    /** The mode switch: at once with no app chosen, after a confirmation otherwise. */
    fun pickMode(mode: AppMode) {
        if (mode == modeFlow.value) return
        if (apps(rulesFlow.value).isEmpty()) {
            modeFlow.value = mode
        } else {
            pendingModeFlow.value = mode
        }
    }

    /** Switches the mode and clears the chosen apps. */
    fun confirmMode() {
        val mode = pendingModeFlow.value ?: return
        pendingModeFlow.value = null
        modeFlow.value = mode
        change { gateway.setApps(mode.list, emptyList()) }
    }

    fun cancelMode() {
        pendingModeFlow.value = null
    }

    /** Adds a rules file's rules and says what it took. */
    fun import(file: String) = change {
        val import = gateway.importRules(file)
        messageFlow.value =
            Strings.imported(import.always.toInt(), import.never.toInt(), import.skipped.size, import.appsWithoutHub.size)
    }

    /** The rules file to export; blocks. */
    fun export(): String = gateway.rulesFile()

    fun dismissMessage() {
        messageFlow.value = null
    }

    private fun change(call: () -> Unit) = background {
        try {
            call()
        } catch (error: Exception) {
            messageFlow.value = failure(error).message
        }
        runCatching { load() }
    }

    private fun load() {
        val rules = gateway.rules()
        rulesFlow.value = rules
        val apps = apps(rules)
        if (apps.isNotEmpty()) {
            modeFlow.value = if (apps.first().list == RuleList.ALWAYS) AppMode.ONLY_THESE else AppMode.ALL_EXCEPT
        }
    }

    companion object {
        fun apps(rules: List<RuleRecord>): List<RuleRecord> = rules.filter { it.app }

        fun domains(rules: List<RuleRecord>): List<RuleRecord> = rules.filterNot { it.app }

        /** What a chip shows. */
        fun shown(rules: List<RuleRecord>, filter: RuleFilter): List<RuleRecord> = when (filter) {
            RuleFilter.ALL -> rules
            RuleFilter.ALWAYS -> rules.filter { it.list == RuleList.ALWAYS }
            RuleFilter.NEVER -> rules.filter { it.list == RuleList.NEVER }
            RuleFilter.APPS -> apps(rules)
        }

        /** How many rules a chip counts. */
        fun count(rules: List<RuleRecord>, filter: RuleFilter): Int = shown(rules, filter).size

        fun other(list: RuleList): RuleList = if (list == RuleList.ALWAYS) RuleList.NEVER else RuleList.ALWAYS

        /** The row of a domain, address or port rule among `rules`, on a phone with `hubs`. */
        fun row(rule: RuleRecord, rules: List<RuleRecord>, hubs: List<HubRecord>): RuleRow {
            val named = rule.hub?.takeIf { rule.list == RuleList.ALWAYS && hubs.isNotEmpty() }?.let { Hubs.ruleHub(hubs, it) }
            val hub = named.takeIf { hubs.size > 1 || it == RuleHub.Removed }
            val through = when (hub) {
                is RuleHub.Through -> Strings.ruleThrough(hub.hub)
                is RuleHub.OffButUsed -> Strings.ruleThrough(hub.hub)
                is RuleHub.Skipped -> Strings.ruleThrough(hub.hub)
                RuleHub.Removed -> null
                null -> Strings.RULE_SELECTED_HUB.takeIf { hubs.size > 1 && rule.list == RuleList.ALWAYS }
            }
            val problem = when (hub) {
                is RuleHub.OffButUsed -> RuleProblem(Strings.ruleHubOff(hub.hub), isWarning = false)
                is RuleHub.Skipped -> RuleProblem(Strings.ruleHubSkipped(hub.hub), isWarning = true)
                RuleHub.Removed -> RuleProblem(Strings.RULE_HUB_REMOVED, isWarning = false)
                is RuleHub.Through, null -> null
            }
            val overridden = rules.firstOrNull { it.list != rule.list && overrides(rule, it) }?.let { Strings.overrides(it.value) }
            return RuleRow(rule, detail(rule, overridden, through), problem, isInactive = hub == RuleHub.Removed)
        }

        /** What the rule covers and its hub; a domain with subdomains says so only when alone. */
        private fun detail(rule: RuleRecord, overridden: String?, through: String?): String {
            val kind = RuleKind.of(rule.value)
            val what = when {
                kind != RuleKind.DOMAIN -> kind.text
                overridden != null -> null
                !rule.subdomains -> Strings.THIS_ONLY
                through == null -> kind.text
                else -> null
            }
            return listOfNotNull(what, overridden, through)
                .mapIndexed { index, part -> if (index == 0) part.replaceFirstChar(Char::uppercase) else part.replaceFirstChar(Char::lowercase) }
                .joinToString(", ")
        }

        /** Whether `rule` wins over `broader` where they overlap, being inside it and narrower. */
        fun overrides(rule: RuleRecord, broader: RuleRecord): Boolean {
            if (rule.app || broader.app) return false
            val outer = RuleKind.of(broader.value)
            return when (RuleKind.of(rule.value)) {
                RuleKind.DOMAIN -> outer == RuleKind.DOMAIN && broader.subdomains &&
                    (rule.value.endsWith("." + broader.value) || (rule.value == broader.value && !rule.subdomains))
                RuleKind.ADDRESS -> outer == RuleKind.RANGE && Hubs.overlap(rule.value + "/32", broader.value)
                RuleKind.RANGE -> outer == RuleKind.RANGE &&
                    prefixLength(rule.value) > prefixLength(broader.value) && Hubs.overlap(rule.value, broader.value)
                RuleKind.PORTS -> outer == RuleKind.PORTS && portsInside(rule.value, broader.value)
            }
        }

        private fun prefixLength(range: String): Int = range.substringAfter('/').toIntOrNull() ?: 0

        private fun portsInside(ports: String, outer: String): Boolean {
            if (!ports.substringBefore('/').equals(outer.substringBefore('/'), ignoreCase = true)) return false
            val (first, last) = portRange(ports) ?: return false
            val (outerFirst, outerLast) = portRange(outer) ?: return false
            return first >= outerFirst && last <= outerLast && last - first < outerLast - outerFirst
        }

        private fun portRange(ports: String): Pair<Int, Int>? {
            val range = ports.substringAfter('/')
            val first = range.substringBefore('-').toIntOrNull() ?: return null
            val last = range.substringAfter('-').toIntOrNull() ?: return null
            return first to last
        }

        /**
         * The Through field for a rule that names the hub `via`; empty with one hub and a rule that
         * names none. A hub that is gone stays an option, so that saving as is changes nothing.
         */
        fun throughOptions(hubs: List<HubRecord>, via: String?): List<ThroughOption> {
            if (hubs.size < 2 && via == null) return emptyList()
            return buildList {
                add(ThroughOption(null, Strings.throughSelected(hubs.firstOrNull { it.selected }?.name.orEmpty()), null))
                Hubs.inOrder(hubs).forEach { hub ->
                    val isOff = Hubs.state(hub) == HubState.OFF
                    add(
                        ThroughOption(
                            hub.id,
                            if (isOff) Strings.throughOff(hub.name) else hub.name,
                            if (isOff) Strings.throughNoteOff(hub.name) else Strings.throughNote(hub.name),
                        ),
                    )
                }
                if (via != null && hubs.none { it.id == via }) {
                    add(ThroughOption(via, Strings.REMOVED_HUB, Strings.REMOVED_HUB_NOTE))
                }
            }
        }
    }
}

/** An installed application as the picker lists it. */
data class InstalledApp(val label: String, val packageName: String, val system: Boolean)

/** The phone's applications; Android's package manager in the app. */
fun interface AppCatalog {
    fun installed(): List<InstalledApp>
}

/** The app picker: search, system apps, and the packages chosen. */
class AppPickerModel(
    private val catalog: AppCatalog,
    private val background: Background,
    chosen: Collection<String>,
    /** GrouPN's own package, never listed: it always uses the VPN. */
    private val own: String,
) {
    private val appsFlow = MutableStateFlow<List<InstalledApp>?>(null)
    val apps: StateFlow<List<InstalledApp>?> = appsFlow

    private val chosenFlow = MutableStateFlow(chosen.toSet())
    val chosen: StateFlow<Set<String>> = chosenFlow

    private val queryFlow = MutableStateFlow("")
    val query: StateFlow<String> = queryFlow

    private val systemFlow = MutableStateFlow(false)
    val showSystem: StateFlow<Boolean> = systemFlow

    fun load() = background {
        appsFlow.value = catalog.installed().filter { it.packageName != own }.sortedBy { it.label.lowercase() }
    }

    fun search(text: String) {
        queryFlow.value = text
    }

    fun showSystem(show: Boolean) {
        systemFlow.value = show
    }

    fun toggle(packageName: String) {
        chosenFlow.value = chosenFlow.value.let { if (packageName in it) it - packageName else it + packageName }
    }

    companion object {
        /**
         * The apps to list: chosen ones always, system ones only when asked, each matching the
         * query by label or package.
         */
        fun visible(apps: List<InstalledApp>, chosen: Set<String>, query: String, showSystem: Boolean): List<InstalledApp> {
            val text = query.trim()
            return apps.filter { app ->
                (showSystem || !app.system || app.packageName in chosen) &&
                    (text.isEmpty() || app.label.contains(text, ignoreCase = true) || app.packageName.contains(text, ignoreCase = true))
            }
        }
    }
}
