package tech.mehran.groupn.ui

import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import tech.mehran.groupn.Strings
import tech.mehran.groupn.core.NetworkGateway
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

/** The Rules tab, the add sheet, the app mode and the rules file. */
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

    private val messageFlow = MutableStateFlow<String?>(null)
    val message: StateFlow<String?> = messageFlow

    fun refresh() = background { load() }

    fun show(filter: RuleFilter) {
        filterFlow.value = filter
    }

    /** Adds a domain, address or range; `done` gets the refusal, or null. */
    fun add(list: RuleList, value: String, subdomains: Boolean, done: (String?) -> Unit) = background {
        try {
            gateway.addRule(list, value.trim(), subdomains)
            load()
            done(null)
        } catch (error: Exception) {
            done(failure(error).message)
        }
    }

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
        messageFlow.value = Strings.imported(import.always.toInt(), import.never.toInt(), import.skipped.size)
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

        /**
         * The second line of a domain rule: a broader rule of the other list that it overrides,
         * as the canvas shows "Overrides example.com", else whether it takes subdomains.
         */
        fun note(rule: RuleRecord, rules: List<RuleRecord>): String {
            if (rule.app) return rule.value
            val overridden = rules.firstOrNull { other ->
                !other.app && other.list != rule.list && other.subdomains && rule.value.endsWith("." + other.value)
            }
            return when {
                overridden != null -> Strings.overrides(overridden.value)
                rule.subdomains -> Strings.AND_SUBDOMAINS
                else -> Strings.THIS_ONLY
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
