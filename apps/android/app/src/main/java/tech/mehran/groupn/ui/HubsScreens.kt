package tech.mehran.groupn.ui

import android.view.accessibility.AccessibilityManager
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.wrapContentWidth
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.ProvideTextStyle
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusProperties
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.unit.dp
import tech.mehran.groupn.Strings
import tech.mehran.groupn.ui.theme.AddressStyle
import tech.mehran.groupn.ui.theme.LocalTunnelColors
import uniffi.mobile_core.RuleRecord

/** The list's widest column on a large screen, and from which width it has an address column. */
private const val LIST_MAX_DP = 640
private const val ADDRESS_COLUMN_FROM_DP = 560

/** The width of a list on a large screen: at the start, not across the whole window. */
private fun Modifier.listWidth() = wrapContentWidth(Alignment.Start).widthIn(max = LIST_MAX_DP.dp).fillMaxWidth()

/** From this font scale a row's button goes under the row's texts instead of beside them. */
const val STACK_FROM_FONT_SCALE = 1.3f

/** What the Hubs page asks of the models; each names its hub by id. */
class HubsActions(
    val back: () -> Unit,
    val openTab: (Tab) -> Unit,
    val add: () -> Unit,
    val select: (String) -> Unit,
    val connect: (String) -> Unit,
    val disconnect: (String) -> Unit,
    val copyAddress: (String) -> Unit,
    val openRename: (String) -> Unit,
    val typeName: (String) -> Unit,
    val saveName: () -> Unit,
    val openRemove: (String) -> Unit,
    val confirmRemove: () -> Unit,
    val closeDialogs: () -> Unit,
)

/**
 * The Hubs page: each hub with its state, the one that is selected, and what can be done with it.
 * `note` says why no hub runs now, on a network not chosen.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun HubsScreen(page: HubsPage, rules: List<RuleRecord>, note: String?, snackbar: SnackbarHostState, actions: HubsActions) {
    BoxWithConstraints(Modifier.fillMaxSize()) {
        val isWide = hasRail(maxWidth)
        Row(Modifier.fillMaxSize()) {
            if (isWide) TabRail(Tab.STATUS, actions.openTab)
            Scaffold(
                topBar = {
                    TopAppBar(
                        title = { Text(Strings.HUBS, Modifier.semantics { heading() }) },
                        navigationIcon = { IconButton(actions.back) { Icon(GroupnIcons.Back, Strings.BACK) } },
                        actions = { if (isWide) AddHubButton(!page.isFull, actions.add) },
                    )
                },
                floatingActionButton = {
                    if (!isWide && !page.isFull) FloatingAddButton(Strings.ADD_HUB, actions.add)
                },
                snackbarHost = { SnackbarHost(snackbar) },
                modifier = Modifier.weight(1f),
            ) { padding ->
                Column(
                    Modifier
                        .fillMaxSize()
                        .padding(padding)
                        .verticalScroll(rememberScrollState())
                        .padding(horizontal = 16.dp)
                        .listWidth(),
                    verticalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    val muted = MaterialTheme.colorScheme.onSurfaceVariant
                    ProvideTextStyle(MaterialTheme.typography.bodyMedium) {
                        Text(page.summary, Modifier.padding(horizontal = 8.dp), color = muted)
                        note?.let { Text(it, Modifier.padding(horizontal = 8.dp)) }
                        HubList(page, rules, actions)
                        Text(Strings.HUBS_INTRO, Modifier.padding(horizontal = 8.dp), color = muted)
                        if (page.isFull) {
                            if (!isWide) AddHubButton(enabled = false, actions.add, Modifier.padding(horizontal = 8.dp))
                            Text(Strings.hubLimit(page.max), Modifier.padding(horizontal = 8.dp), color = muted)
                        }
                    }
                    Spacer(Modifier.height(96.dp))
                }
            }
        }
    }
    page.rename?.let { RenameHubDialog(it, actions) }
    page.removing?.let { hub -> RemoveHubDialog(hub.name, Hubs.rulesThrough(rules, hub.id), actions) }
}

@Composable
private fun AddHubButton(enabled: Boolean, add: () -> Unit, modifier: Modifier = Modifier) {
    FilledTonalButton(add, modifier.padding(end = 12.dp).heightIn(min = 48.dp), enabled = enabled) {
        Icon(GroupnIcons.Plus, null, Modifier.size(20.dp))
        Spacer(Modifier.width(8.dp))
        Text(Strings.ADD_HUB)
    }
}

/** The hubs as one radio group; a screen reader moves on to the next row once one is removed. */
@Composable
private fun HubList(page: HubsPage, rules: List<RuleRecord>, actions: HubsActions) {
    val rows = page.rows(rules)
    val context = LocalContext.current
    val isExplored = remember(page.removing) {
        context.getSystemService(AccessibilityManager::class.java).isTouchExplorationEnabled
    }
    val requesters = remember { mutableMapOf<String, FocusRequester>() }
    var shown by remember { mutableStateOf(rows.map { it.id }) }
    LaunchedEffect(rows.map { it.id }) {
        val ids = rows.map { it.id }
        val gone = shown.indexOfFirst { it !in ids }
        shown = ids
        if (gone >= 0 && isExplored) ids.getOrNull(gone.coerceAtMost(ids.lastIndex))?.let { requesters[it]?.requestFocus() }
    }
    BoxWithConstraints {
        val hasAddresses = maxWidth >= ADDRESS_COLUMN_FROM_DP.dp
        Column(
            Modifier.selectableGroup().semantics { contentDescription = Strings.SELECTED_HUB },
            verticalArrangement = Arrangement.spacedBy(2.dp),
        ) {
            rows.forEachIndexed { index, row ->
                key(row.id) {
                    val requester = remember { requesters.getOrPut(row.id) { FocusRequester() } }
                    Surface(color = MaterialTheme.colorScheme.surfaceContainerLow, shape = groupShape(index, rows.size), modifier = Modifier.fillMaxWidth()) {
                        HubRowContent(row, hasAddresses, requester, isExplored, actions)
                    }
                }
            }
        }
    }
}

@Composable
private fun HubRowContent(row: HubRow, hasAddresses: Boolean, requester: FocusRequester, isExplored: Boolean, actions: HubsActions) {
    val down = LocalTunnelColors.current.down
    val muted = MaterialTheme.colorScheme.onSurfaceVariant
    val isStacked = LocalDensity.current.fontScale >= STACK_FROM_FONT_SCALE
    Column {
        Row(Modifier.padding(end = 4.dp).heightIn(min = 76.dp), verticalAlignment = Alignment.CenterVertically) {
            Row(
                Modifier
                    .weight(1f)
                    .heightIn(min = 76.dp)
                    .semantics { liveRegion = LiveRegionMode.Polite }
                    .focusRequester(requester)
                    .focusProperties { if (isExplored) canFocus = true }
                    .selectable(row.isSelected, role = Role.RadioButton) { actions.select(row.id) }
                    .padding(start = 18.dp, end = 8.dp, top = 8.dp, bottom = 8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Box(Modifier.size(20.dp), contentAlignment = Alignment.Center) {
                    // Its own semantics would hide the row's text behind a progress value.
                    if (row.isSelecting) {
                        CircularProgressIndicator(Modifier.size(18.dp).clearAndSetSemantics {}, strokeWidth = 2.dp)
                    } else {
                        RadioButton(row.isSelected, null)
                    }
                }
                Spacer(Modifier.width(14.dp))
                Column {
                    Text(row.name, style = MaterialTheme.typography.titleMedium)
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        val isDown = row.state == HubState.UNREACHABLE
                        if (isDown) {
                            Icon(GroupnIcons.Warning, null, Modifier.size(14.dp), tint = down)
                            Spacer(Modifier.width(4.dp))
                        }
                        Text(row.stateLine, color = if (isDown) down else muted)
                    }
                }
            }
            if (hasAddresses) {
                Column(Modifier.width(150.dp).semantics(mergeDescendants = true) {}) {
                    Text(Strings.MY_ADDRESS, style = MaterialTheme.typography.labelMedium, color = muted)
                    Text(row.address, style = AddressStyle.copy(fontSize = MaterialTheme.typography.bodyMedium.fontSize))
                }
            }
            if (!isStacked) {
                Box(if (hasAddresses) Modifier.widthIn(min = 144.dp) else Modifier, contentAlignment = Alignment.CenterEnd) {
                    HubButton(row, actions)
                }
            }
            HubMenu(row, actions)
        }
        if (isStacked) Box(Modifier.padding(start = 56.dp, bottom = 8.dp)) { HubButton(row, actions) }
        row.note?.let {
            Text(
                it.text,
                Modifier.padding(start = 56.dp, end = 20.dp, bottom = 14.dp).semantics { liveRegion = LiveRegionMode.Polite },
                color = if (it.isError) down else muted,
            )
        }
    }
}

@Composable
private fun HubButton(row: HubRow, actions: HubsActions) {
    val action = row.action ?: return
    FilledTonalButton(
        onClick = { if (action == HubAction.CONNECT) actions.connect(row.id) else actions.disconnect(row.id) },
        modifier = Modifier.semantics { contentDescription = action.name(row.name) },
    ) { Text(action.label) }
}

@Composable
private fun HubMenu(row: HubRow, actions: HubsActions) {
    var menu by remember { mutableStateOf(false) }
    val pick = { act: (String) -> Unit ->
        menu = false
        act(row.id)
    }
    Box {
        IconButton({ menu = true }) { Icon(GroupnIcons.More, Strings.moreFor(row.name)) }
        DropdownMenu(menu, { menu = false }) {
            if (!row.isSelected) DropdownMenuItem({ Text(Strings.selectHub(row.name)) }, { pick(actions.select) })
            DropdownMenuItem({ Text(Strings.copyAddressOn(row.name)) }, {
                menu = false
                actions.copyAddress(row.address)
            })
            DropdownMenuItem({ Text(Strings.renameHubItem(row.name)) }, { pick(actions.openRename) })
            DropdownMenuItem(
                { Text(if (row.isSelected) Strings.removeHubSelected(row.name) else Strings.removeHubItem(row.name)) },
                { pick(actions.openRemove) },
                enabled = !row.isSelected,
            )
        }
    }
}

@Composable
private fun RenameHubDialog(dialog: RenameHub, actions: HubsActions) {
    val field = remember { FocusRequester() }
    LaunchedEffect(Unit) { field.requestFocus() }
    AlertDialog(
        onDismissRequest = actions.closeDialogs,
        title = { Text(Strings.renameHubTitle(dialog.name)) },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(16.dp)) {
                Text(Strings.renameHubBody(dialog.name))
                HubNameField(
                    Strings.NAME,
                    dialog.input,
                    dialog.error,
                    Strings.HUB_NAME_HINT,
                    actions.typeName,
                    Modifier.focusRequester(field),
                    // In landscape the keyboard covers the dialog's buttons.
                    KeyboardActions(onDone = { actions.saveName() }),
                )
            }
        },
        confirmButton = { TextButton(actions.saveName, enabled = dialog.canSave) { Text(Strings.RENAME_HUB) } },
        dismissButton = { TextButton(actions.closeDialogs) { Text(Strings.CANCEL) } },
    )
}

@Composable
private fun HubNameField(
    label: String,
    value: String,
    error: String?,
    hint: String,
    type: (String) -> Unit,
    modifier: Modifier = Modifier,
    keyboardActions: KeyboardActions = KeyboardActions.Default,
) {
    OutlinedTextField(
        value,
        type,
        label = { Text(label) },
        isError = error != null,
        supportingText = { Text(error ?: hint) },
        singleLine = true,
        keyboardOptions = KeyboardOptions(KeyboardCapitalization.None, autoCorrectEnabled = false, imeAction = ImeAction.Done),
        keyboardActions = keyboardActions,
        modifier = modifier.fillMaxWidth(),
    )
}

@Composable
private fun RemoveHubDialog(hub: String, rules: Int, actions: HubsActions) {
    AlertDialog(
        onDismissRequest = actions.closeDialogs,
        title = { Text(Strings.removeHubTitle(hub)) },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(16.dp)) {
                Text(Strings.removeHubBody(hub))
                if (rules > 0) Text(Strings.removeHubRules(hub, rules))
            }
        },
        confirmButton = {
            TextButton(actions.confirmRemove) { Text(Strings.remove(hub), color = LocalTunnelColors.current.down, fontWeight = FontWeight.SemiBold) }
        },
        dismissButton = { TextButton(actions.closeDialogs) { Text(Strings.CANCEL) } },
    )
}

/**
 * What a bundle adds beside the hubs here, or which one it replaces: nothing is imported before
 * the button. `selected` is the selected hub's name; `limit` says why there is no room to add.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun HubReviewScreen(
    review: HubReview,
    selected: String,
    limit: String?,
    backLabel: String,
    back: () -> Unit,
    typeName: (String) -> Unit,
    import: (connects: Boolean) -> Unit,
) {
    val name = review.name
    Scaffold(
        topBar = {
            TopAppBar(
                title = { Text(if (review.replaces) Strings.replaceHub(name) else Strings.ADD_HUB, Modifier.semantics { heading() }) },
                navigationIcon = { IconButton(back) { Icon(GroupnIcons.Back, backLabel) } },
            )
        },
    ) { padding ->
        Column(
            Modifier.fillMaxSize().padding(padding).verticalScroll(rememberScrollState()).padding(horizontal = 16.dp).listWidth(),
            verticalArrangement = Arrangement.spacedBy(14.dp),
        ) {
            if (!review.replaces) {
                HubNameField(Strings.NAME_ON_THIS_PHONE, name, review.nameError, Strings.NAME_ON_THIS_PHONE_HINT, typeName, Modifier.padding(horizontal = 8.dp))
            }
            Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Fact(Strings.DEVICE, review.preview.name, groupShape(0, 3))
                val now = review.addressNow
                if (now == null) {
                    Fact(Strings.ADDRESS, review.preview.address, groupShape(1, 3), mono = true)
                    Fact(Strings.PROFILES, "LAN, Internet, Full", groupShape(2, 3))
                } else {
                    Fact(Strings.ADDRESS_NOW, now, groupShape(1, 3), mono = true)
                    Fact(Strings.NEW_ADDRESS, review.preview.address, groupShape(2, 3), mono = true)
                }
            }
            Surface(color = MaterialTheme.colorScheme.surfaceContainerHigh, shape = RoundedCornerShape(24.dp), modifier = Modifier.fillMaxWidth()) {
                val added = if (review.nameError == null) name.trim() else Strings.THE_NEW_HUB
                Text(
                    when {
                        review.replaces -> Strings.replaceHubNote(name)
                        else -> limit ?: Strings.addHubNote(selected, added)
                    },
                    Modifier.padding(horizontal = 20.dp, vertical = 14.dp),
                )
            }
            review.error?.let {
                Text(it, Modifier.padding(horizontal = 8.dp).semantics { liveRegion = LiveRegionMode.Polite }, color = LocalTunnelColors.current.down)
            }
            if (review.replaces) {
                BigButton(Strings.replaceHub(name), { import(false) }, enabled = !review.importing)
                BigButton(Strings.CANCEL, back, tonal = true, enabled = !review.importing)
            } else {
                val canAdd = !review.importing && review.nameError == null && limit == null
                BigButton(Strings.ADD_AND_CONNECT, { import(true) }, enabled = canAdd)
                BigButton(Strings.ADD_ONLY, { import(false) }, tonal = true, enabled = canAdd)
            }
            Text(Strings.DELETE_THE_BUNDLE, Modifier.padding(horizontal = 8.dp), color = MaterialTheme.colorScheme.onSurfaceVariant)
            Spacer(Modifier.height(24.dp))
        }
    }
}
