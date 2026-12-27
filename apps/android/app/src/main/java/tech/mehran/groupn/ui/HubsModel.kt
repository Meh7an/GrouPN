package tech.mehran.groupn.ui

import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.getAndUpdate
import kotlinx.coroutines.flow.update
import tech.mehran.groupn.Strings
import tech.mehran.groupn.core.HubsGateway
import uniffi.mobile_core.Connection
import uniffi.mobile_core.HubRecord
import uniffi.mobile_core.Profile
import uniffi.mobile_core.RuleList
import uniffi.mobile_core.RuleRecord
import uniffi.mobile_core.Status

/** How far a hub is, as its row says it. */
enum class HubState(val text: String) {
    OFF(Strings.OFF),
    CONNECTING(Strings.CONNECTING),
    CONNECTED(Strings.CONNECTED),
    RECONNECTING(Strings.RECONNECTING),
    UNREACHABLE(Strings.HUB_UNREACHABLE),
}

/** What the hub a rule names does for the rule now. */
sealed interface RuleHub {
    data class Through(val hub: String) : RuleHub

    /** The hub is off and still carries the rule, without joining its LAN. */
    data class OffButUsed(val hub: String) : RuleHub

    data class Skipped(val hub: String) : RuleHub

    /** The hub is no longer on this phone, so the rule does nothing. */
    data object Removed : RuleHub
}

/** What the screens ask about the hubs of a status, as the desktop apps decide it. */
object Hubs {
    /** How long a hub's name may be, as one DNS label. */
    const val MAX_NAME_CHARS = 63

    private val validName = Regex("[A-Za-z0-9]([A-Za-z0-9-]*[A-Za-z0-9])?")

    fun state(hub: HubRecord): HubState = when (hub.connection) {
        Connection.Off -> HubState.OFF
        is Connection.Connecting -> HubState.CONNECTING
        is Connection.Connected -> HubState.CONNECTED
        is Connection.Reconnecting -> HubState.RECONNECTING
        is Connection.Down -> HubState.UNREACHABLE
    }

    /** The hubs by slot, so that a row keeps its place when another hub is selected. */
    fun inOrder(hubs: List<HubRecord>): List<HubRecord> = hubs.sortedBy { it.slot }

    /** The selected hub's name; null with one hub, where nothing names it. */
    fun selectedName(status: Status?): String? =
        status?.hubs.orEmpty().takeIf { it.size > 1 }?.firstOrNull { it.selected }?.name

    /** The names of the hubs besides the selected one that are in `state`, by slot. */
    fun others(status: Status, state: HubState): List<String> =
        inOrder(status.hubs).filter { !it.selected && state(it) == state }.map { it.name }

    fun connectedCount(hubs: List<HubRecord>): Int = hubs.count { state(it) == HubState.CONNECTED }

    /** Whether a hub besides the selected one is on, so that peers can come from more than one. */
    fun isAnotherOn(hubs: List<HubRecord>): Boolean = hubs.any { !it.selected && state(it) != HubState.OFF }

    /** Whether the user has two hubs or more on, reached or not. */
    fun areSeveralOn(hubs: List<HubRecord>): Boolean = hubs.count { state(it) != HubState.OFF } > 1

    /**
     * What the list of peers is made from; it is read again when this changes. While the selected
     * hub alone is on, that is which one it is.
     */
    fun standing(hubs: List<HubRecord>): List<Any?> = if (isAnotherOn(hubs)) {
        inOrder(hubs).map { listOf(it.id, it.name, it.selected, state(it), (it.connection as? Connection.Connected)?.selection?.profile) }
    } else {
        listOf(hubs.firstOrNull { it.selected }?.id)
    }

    /** What the peers' names are made from; they are read again when this changes. */
    fun naming(hubs: List<HubRecord>): List<Any?> =
        inOrder(hubs).map { listOf(it.id, it.name, it.address, it.selected, state(it), profile(it)) }

    /** The profile the user has the hub on with; null while it is off. */
    private fun profile(hub: HubRecord): Profile? = when (val now = hub.connection) {
        Connection.Off -> null
        is Connection.Connecting -> now.selection.profile
        is Connection.Connected -> now.selection.profile
        is Connection.Reconnecting -> now.selection.profile
        is Connection.Down -> now.selection.profile
    }

    /** Whether the hub is on with a profile that uses its LAN, reached or not. */
    fun wantsLan(hub: HubRecord): Boolean = profile(hub).let { it != null && it != Profile.INTERNET }

    /** Whether the phone is connected to the hub's LAN, where its peers and services are read. */
    fun usesLan(hub: HubRecord): Boolean = state(hub) == HubState.CONNECTED && wantsLan(hub)

    /** How many rules go through the hub `id` by name. */
    fun rulesThrough(rules: List<RuleRecord>, id: String): Int =
        rules.count { it.list == RuleList.ALWAYS && it.hub == id }

    /** What the hub `id` does for a rule that names it. */
    fun ruleHub(hubs: List<HubRecord>, id: String): RuleHub {
        val hub = hubs.firstOrNull { it.id == id } ?: return RuleHub.Removed
        val state = state(hub)
        return when {
            state == HubState.CONNECTING -> RuleHub.Through(hub.name)
            state == HubState.UNREACHABLE || hub.exitUp == false -> RuleHub.Skipped(hub.name)
            state == HubState.OFF -> RuleHub.OffButUsed(hub.name)
            else -> RuleHub.Through(hub.name)
        }
    }

    /**
     * What is wrong with `input` as a hub's name, with a name that would do where one can be made
     * from it; null for a name the core takes.
     */
    fun nameProblem(input: String): String? {
        val name = input.trim()
        val problem = when {
            name.isEmpty() -> return Strings.HUB_NAME_EMPTY
            name.any(Char::isWhitespace) -> Strings.HUB_NAME_SPACES
            !name.all(::isAllowed) -> Strings.HUB_NAME_LETTERS
            name.length > MAX_NAME_CHARS -> Strings.hubNameTooLong(MAX_NAME_CHARS)
            !validName.matches(name) -> Strings.HUB_NAME_HYPHEN
            else -> return null
        }
        return suggestedName(name)?.let { Strings.hubNameTry(problem, it) } ?: problem
    }

    private fun isAllowed(letter: Char) = letter in 'a'..'z' || letter in 'A'..'Z' || letter in '0'..'9' || letter == '-'

    /** `input` in lowercase, with every run of other characters as one hyphen. */
    private fun suggestedName(input: String): String? = input
        .map { if (isAllowed(it)) it else '-' }
        .joinToString("")
        .split('-')
        .filter(String::isNotEmpty)
        .joinToString("-")
        .lowercase()
        .take(MAX_NAME_CHARS)
        .trimEnd('-')
        .ifEmpty { null }

    /** Whether two overlays, as `address/prefix`, share an address. */
    fun overlap(one: String, other: String): Boolean {
        val (first, firstLength) = network(one) ?: return false
        val (second, secondLength) = network(other) ?: return false
        val shift = 32 - minOf(firstLength, secondLength)
        return first shr shift == second shr shift
    }

    private fun network(overlay: String): Pair<Long, Int>? {
        val length = overlay.substringAfter('/', "").toIntOrNull()?.takeIf { it in 0..32 } ?: return null
        val parts = overlay.substringBefore('/').split('.').map { it.toLongOrNull() ?: return null }
        if (parts.size != 4) return null
        return parts.fold(0L) { address, part -> (address shl 8) or part } to length
    }
}

/** What a row's button does. */
enum class HubAction(val label: String) {
    CONNECT(Strings.CONNECT),
    DISCONNECT(Strings.DISCONNECT),
    CANCEL(Strings.CANCEL),
    ;

    /** The button as a screen reader says it: "Disconnect office". */
    fun name(hub: String): String = when (this) {
        CONNECT -> Strings.connectHub(hub)
        DISCONNECT -> Strings.disconnectHub(hub)
        CANCEL -> Strings.cancelHub(hub)
    }
}

/** The line under a hub that needs a word more. */
data class HubNote(val text: String, val isError: Boolean)

/** A hub's row on the Hubs page. */
data class HubRow(
    val id: String,
    val name: String,
    /** This phone's address there. */
    val address: String,
    val isSelected: Boolean,
    val isSelecting: Boolean,
    val state: HubState,
    val stateLine: String,
    val note: HubNote?,
    val action: HubAction?,
)

/** Why the last change to a hub failed; `overlap` while another hub's network was in the way. */
data class HubFailure(val hub: String, val message: String, val overlap: Boolean)

/** The Rename hub dialog. */
data class RenameHub(
    val id: String,
    /** The name the hub has now. */
    val name: String,
    val input: String,
    val saving: Boolean = false,
    val refusal: String? = null,
) {
    /** What is wrong with the name typed, or why the core refused it. */
    val error: String? get() = Hubs.nameProblem(input) ?: refusal

    val canSave: Boolean
        get() = !saving && Hubs.nameProblem(input) == null && !input.trim().equals(name, ignoreCase = true)
}

/** The Hubs page: the hubs by slot, the change on its way, and the dialog open over it. */
data class HubsPage(
    val hubs: List<HubRecord> = emptyList(),
    val max: Int = 0,
    val busy: Boolean = false,
    /** The hub on its way to being the selected one: seconds, when the one before can't be reached. */
    val selecting: String? = null,
    val failure: HubFailure? = null,
    val rename: RenameHub? = null,
    /** The hub the Remove question is about. */
    val removing: HubRecord? = null,
) {
    val isFull: Boolean get() = max > 0 && hubs.size >= max

    /** "2 of 3 connected", with how many can't be reached. */
    val summary: String
        get() {
            val connected = Strings.hubsConnected(Hubs.connectedCount(hubs), hubs.size)
            val unreachable = hubs.count { Hubs.state(it) == HubState.UNREACHABLE }
            return if (unreachable == 0) connected else "$connected · ${Strings.hubsUnreachable(unreachable)}"
        }

    fun rows(rules: List<RuleRecord>): List<HubRow> = hubs.map { hub ->
        val state = Hubs.state(hub)
        val used = Hubs.rulesThrough(rules, hub.id)
        HubRow(
            hub.id,
            hub.name,
            hub.address,
            hub.selected,
            selecting == hub.id,
            state,
            listOfNotNull(state.text, after(hub, state, used)).joinToString(" · "),
            note(hub, state, used),
            action(hub, state),
        )
    }

    private fun after(hub: HubRecord, state: HubState, used: Int): String? = when {
        hub.selected -> Strings.HUB_SELECTED
        selecting == hub.id -> Strings.HUB_SELECTING
        state == HubState.CONNECTED -> Strings.HUB_LAN_ONLY
        state == HubState.OFF && used > 0 && hub.exitUp != false -> Strings.hubUsedBy(used)
        else -> null
    }

    private fun action(hub: HubRecord, state: HubState): HubAction? = when {
        state == HubState.OFF -> HubAction.CONNECT
        hub.selected -> null
        state == HubState.CONNECTING -> HubAction.CANCEL
        else -> HubAction.DISCONNECT
    }

    private fun note(hub: HubRecord, state: HubState, used: Int): HubNote? {
        error(hub, state)?.let { return HubNote(it, isError = true) }
        // An off hub that a rule names has its exit tried all the same.
        val skips = state == HubState.OFF && !hub.selected && used > 0 && hub.exitUp == false
        if (state != HubState.UNREACHABLE && !skips) return null
        val rules = if (used > 0 && !hub.selected) " " + Strings.rulesSkipped(hub.name, used) else ""
        return HubNote(Strings.HUB_KEEPS_TRYING + rules, isError = false)
    }

    /**
     * Why the last change to `hub` failed, or why the core keeps it off. Two hubs on one network
     * read the same either way, and only while the other one is still in the way.
     */
    private fun error(hub: HubRecord, state: HubState): String? {
        val failed = failure?.takeIf { it.hub == hub.id }
        if (state == HubState.OFF && (failed?.overlap == true || hub.refused != null)) {
            inTheWayOf(hub)?.let { return Strings.hubOverlap(hub.name, it.name, hub.overlay) }
        }
        if (failed?.overlap == true) return null
        return failed?.message ?: hub.refused
    }

    /** A hub that is up on the network `hub` needs. */
    fun inTheWayOf(hub: HubRecord): HubRecord? = hubs.firstOrNull { other ->
        other.id != hub.id && Hubs.state(other) != HubState.OFF && Hubs.overlap(other.overlay, hub.overlay)
    }
}

/** The Hubs page's state and its changes, one at a time, each naming its hub by id. */
class HubsModel(private val gateway: HubsGateway, private val background: Background) {
    private val pageFlow = MutableStateFlow(HubsPage())
    val page: StateFlow<HubsPage> = pageFlow

    /** Takes the hubs of a status. A hub that is gone takes its dialog and its error with it. */
    fun apply(status: Status) = pageFlow.update { page ->
        fun isHere(id: String) = status.hubs.any { it.id == id }
        page.copy(
            hubs = Hubs.inOrder(status.hubs),
            max = status.maxHubs.toInt(),
            failure = page.failure?.takeIf { isHere(it.hub) },
            rename = page.rename?.takeIf { isHere(it.id) },
            removing = page.removing?.takeIf { isHere(it.id) },
        )
    }

    fun select(id: String) {
        if (find(id)?.selected != true) change(id, { it.copy(selecting = id) }) { gateway.selectHub(id) }
    }

    /** Turns a hub on, after Android's VPN consent. */
    fun connect(id: String) = change(id, connects = true) { gateway.connectHub(id) }

    /** Turns a hub off; also stops a connect in progress. */
    fun disconnect(id: String) = change(id) { gateway.disconnectHub(id) }

    fun openRename(id: String) {
        val hub = find(id) ?: return
        pageFlow.update { it.copy(rename = RenameHub(id, hub.name, hub.name)) }
    }

    fun typeName(text: String) = pageFlow.update { page ->
        page.copy(rename = page.rename?.copy(input = text, refusal = null))
    }

    /** Saves the name; one the core refuses stays in the dialog with the reason. */
    fun saveName() {
        val dialog = pageFlow.value.rename?.takeIf { it.canSave } ?: return
        if (!begin { it.copy(rename = dialog.copy(saving = true)) }) return
        background {
            val refusal = refusalOf { gateway.renameHub(dialog.id, dialog.input.trim()) }
            pageFlow.update { page ->
                page.copy(
                    busy = false,
                    rename = if (refusal == null) null else page.rename?.copy(saving = false, refusal = refusal),
                )
            }
        }
    }

    /** Asks before a hub is removed. The selected one can't be: another one is selected first. */
    fun openRemove(id: String) {
        val hub = find(id)?.takeUnless { it.selected } ?: return
        pageFlow.update { it.copy(removing = hub) }
    }

    fun confirmRemove() {
        val hub = pageFlow.value.removing ?: return
        closeDialogs()
        change(hub.id) { gateway.removeHub(hub.id) }
    }

    fun closeDialogs() = pageFlow.update { it.copy(rename = null, removing = null) }

    private fun find(id: String): HubRecord? = pageFlow.value.hubs.firstOrNull { it.id == id }

    /** Nothing moves ahead of the core: the next status brings what changed. */
    private fun change(
        id: String,
        mark: (HubsPage) -> HubsPage = { it },
        connects: Boolean = false,
        call: () -> Unit,
    ) {
        if (!begin(mark)) return
        background {
            val refusal = refusalOf(call)
            pageFlow.update { page ->
                val overlap = connects && page.hubs.firstOrNull { it.id == id }?.let(page::inTheWayOf) != null
                page.copy(busy = false, selecting = null, failure = refusal?.let { HubFailure(id, it, overlap) })
            }
        }
    }

    /** Marks a change as on its way, dropping the last error; false while another one is. */
    private fun begin(mark: (HubsPage) -> HubsPage): Boolean =
        !pageFlow.getAndUpdate { if (it.busy) it else mark(it).copy(busy = true, failure = null) }.busy

    private fun refusalOf(call: () -> Unit): String? = try {
        call()
        null
    } catch (error: Exception) {
        failure(error).message
    }
}
