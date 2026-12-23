package tech.mehran.groupn.ui

import android.graphics.drawable.Drawable
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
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
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.Checkbox
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ExposedDropdownMenuAnchorType
import androidx.compose.material3.ExposedDropdownMenuBox
import androidx.compose.material3.FilterChip
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.PathEffect
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import androidx.core.graphics.drawable.toBitmap
import tech.mehran.groupn.Strings
import tech.mehran.groupn.ui.theme.LocalTunnelColors
import uniffi.mobile_core.HubRecord
import uniffi.mobile_core.RuleList
import uniffi.mobile_core.RuleRecord

/** The Rules tab's import and export menu. */
@Composable
fun RulesMenu(importFile: () -> Unit, exportFile: () -> Unit) {
    var menu by remember { mutableStateOf(false) }
    Box {
        IconButton({ menu = true }) { Icon(GroupnIcons.ImportExport, Strings.IMPORT_OR_EXPORT) }
        DropdownMenu(menu, { menu = false }) {
            DropdownMenuItem({ Text(Strings.IMPORT_RULES) }, { menu = false; importFile() })
            DropdownMenuItem({ Text(Strings.EXPORT_RULES) }, { menu = false; exportFile() })
        }
    }
}

/**
 * The Always or Never tag: teal and solid for Always, grey and dashed for Never, grey and dotted
 * for a rule that does nothing now.
 */
@Composable
private fun ListTag(list: RuleList, isInactive: Boolean = false) {
    val tunnel = LocalTunnelColors.current
    val always = list == RuleList.ALWAYS
    val color = if (always && !isInactive) tunnel.tunnel else tunnel.direct
    val dashes = when {
        isInactive -> floatArrayOf(2f, 2f)
        always -> null
        else -> floatArrayOf(4f, 3f)
    }
    Row(
        Modifier
            .border(1.dp, color, RoundedCornerShape(12.dp))
            .padding(horizontal = 8.dp, vertical = 2.dp)
            .clearAndSetSemantics { contentDescription = if (always) Strings.ALWAYS_TAG else Strings.NEVER_TAG },
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Canvas(Modifier.width(14.dp).height(2.dp)) {
            val effect = dashes?.let { lengths -> PathEffect.dashPathEffect(FloatArray(lengths.size) { lengths[it] * density }) }
            drawLine(color, Offset(0f, center.y), Offset(size.width, center.y), strokeWidth = size.height, pathEffect = effect)
        }
        Spacer(Modifier.width(6.dp))
        Text(if (always) Strings.ALWAYS else Strings.NEVER, style = MaterialTheme.typography.labelMedium, color = color, fontWeight = FontWeight.SemiBold)
    }
}

/** What a domain, address or port rule's menu does. */
class RuleActions(val edit: (RuleRecord) -> Unit, val move: (RuleRecord) -> Unit, val remove: (RuleRecord) -> Unit)

/**
 * The Rules tab: the chips, the domain, address and port rules, then the app mode and the apps in
 * it; with no rule at all, the canvas's "No rules yet". With several `hubs` it says which one
 * carries each rule.
 */
@Composable
fun RulesTab(
    rules: List<RuleRecord>,
    hubs: List<HubRecord>,
    filter: RuleFilter,
    mode: AppMode,
    labels: Map<String, String>,
    icons: (String) -> Drawable?,
    show: (RuleFilter) -> Unit,
    actions: RuleActions,
    pickMode: (AppMode) -> Unit,
    chooseApps: () -> Unit,
    add: () -> Unit,
    importFile: () -> Unit,
) {
    if (rules.isEmpty() && filter == RuleFilter.ALL) {
        Column(
            Modifier.fillMaxSize().padding(horizontal = 32.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(16.dp, Alignment.CenterVertically),
        ) {
            Box(Modifier.size(96.dp).background(MaterialTheme.colorScheme.surfaceContainerHigh, CircleShape), contentAlignment = Alignment.Center) {
                Icon(GroupnIcons.Rules, null, Modifier.size(44.dp), tint = MaterialTheme.colorScheme.onSurfaceVariant)
            }
            Text(Strings.NO_RULES_YET, style = MaterialTheme.typography.headlineSmall, fontWeight = FontWeight.SemiBold)
            Text(Strings.NO_RULES_BODY, style = MaterialTheme.typography.bodyLarge, color = MaterialTheme.colorScheme.onSurfaceVariant)
            Button(add, Modifier.heightIn(min = 56.dp)) { Text(Strings.ADD_RULE) }
            TextButton(importFile) { Text(Strings.IMPORT_A_RULES_FILE) }
            Spacer(Modifier.height(24.dp))
            AppModeBlock(mode, emptyList(), labels, icons, pickMode, chooseApps, actions.remove)
        }
        return
    }
    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(horizontal = 16.dp)) {
        if (hubs.size > 1) {
            hubs.firstOrNull { it.selected }?.let {
                Text(Strings.rulesUse(it.name), Modifier.padding(start = 8.dp, end = 8.dp, bottom = 8.dp), color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
        }
        Row(Modifier.horizontalScroll(rememberScrollState()).semantics { contentDescription = Strings.SHOW }, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            RuleFilter.entries.forEach { chip ->
                FilterChip(
                    selected = chip == filter,
                    onClick = { show(chip) },
                    label = { Text("${chipName(chip)} · ${RulesModel.count(rules, chip)}") },
                )
            }
        }
        val shown = RulesModel.shown(rules, filter)
        val domains = RulesModel.domains(shown)
        if (filter != RuleFilter.APPS) {
            SectionTitle(Strings.DOMAINS_AND_ADDRESSES)
            if (domains.isEmpty()) Placeholder(Strings.NO_DOMAIN_RULES)
            Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                domains.forEachIndexed { index, rule ->
                    DomainRow(RulesModel.row(rule, rules, hubs), groupShape(index, domains.size), actions)
                }
            }
        }
        AppModeBlock(mode, RulesModel.apps(shown), labels, icons, pickMode, chooseApps, actions.remove)
        Spacer(Modifier.height(96.dp))
    }
}

private fun chipName(filter: RuleFilter) = when (filter) {
    RuleFilter.ALL -> Strings.ALL
    RuleFilter.ALWAYS -> Strings.ALWAYS
    RuleFilter.NEVER -> Strings.NEVER
    RuleFilter.APPS -> Strings.APPS
}

@Composable
private fun DomainRow(row: RuleRow, shape: RoundedCornerShape, actions: RuleActions) {
    val muted = MaterialTheme.colorScheme.onSurfaceVariant
    Surface(color = MaterialTheme.colorScheme.surfaceContainerLow, shape = shape, modifier = Modifier.fillMaxWidth()) {
        Row(Modifier.padding(start = 16.dp, end = 4.dp).heightIn(min = 76.dp), verticalAlignment = Alignment.CenterVertically) {
            Row(
                Modifier.weight(1f).padding(vertical = 6.dp).semantics(mergeDescendants = true) {},
                verticalAlignment = Alignment.CenterVertically,
            ) {
                ListTag(row.rule.list, row.isInactive)
                Spacer(Modifier.width(12.dp))
                Column {
                    Text(row.rule.value, style = MaterialTheme.typography.bodyLarge)
                    Text(row.detail, color = muted)
                    row.problem?.let { problem ->
                        val tone = if (problem.isWarning) LocalTunnelColors.current.bypassed else muted
                        Row(verticalAlignment = Alignment.CenterVertically) {
                            Icon(if (problem.isWarning) GroupnIcons.Warning else GroupnIcons.Info, null, Modifier.size(14.dp), tint = tone)
                            Spacer(Modifier.width(4.dp))
                            Text(problem.text, style = MaterialTheme.typography.labelMedium, color = tone)
                        }
                    }
                }
            }
            RuleMenu(row, actions)
        }
    }
}

@Composable
private fun RuleMenu(row: RuleRow, actions: RuleActions) {
    var menu by remember { mutableStateOf(false) }
    val pick = { act: (RuleRecord) -> Unit ->
        menu = false
        act(row.rule)
    }
    Box {
        IconButton({ menu = true }) { Icon(GroupnIcons.More, Strings.actionsFor(row.rule.value)) }
        DropdownMenu(menu, { menu = false }) {
            DropdownMenuItem({ Text(Strings.EDIT_ITEM) }, { pick(actions.edit) })
            DropdownMenuItem({ Text(if (row.isAlways) Strings.MOVE_TO_NEVER else Strings.MOVE_TO_ALWAYS) }, { pick(actions.move) })
            DropdownMenuItem({ Text(Strings.remove(row.rule.value)) }, { pick(actions.remove) })
        }
    }
}

@Composable
private fun AppModeBlock(
    mode: AppMode,
    apps: List<RuleRecord>,
    labels: Map<String, String>,
    icons: (String) -> Drawable?,
    pickMode: (AppMode) -> Unit,
    chooseApps: () -> Unit,
    remove: (RuleRecord) -> Unit,
) {
    Column(Modifier.fillMaxWidth()) {
        SectionTitle(Strings.APPS)
        val modes = AppMode.entries
        SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth().heightIn(min = 48.dp).semantics { contentDescription = Strings.WHICH_APPS }) {
            modes.forEachIndexed { index, choice ->
                SegmentedButton(choice == mode, { pickMode(choice) }, SegmentedButtonDefaults.itemShape(index, modes.size), icon = {}) {
                    Text(if (choice == AppMode.ALL_EXCEPT) Strings.ALL_APPS_EXCEPT else Strings.ONLY_THESE_APPS)
                }
            }
        }
        Text(
            if (mode == AppMode.ALL_EXCEPT) Strings.ALL_EXCEPT_BODY else Strings.ONLY_THESE_BODY,
            Modifier.padding(horizontal = 8.dp, vertical = 8.dp),
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
            apps.forEachIndexed { index, rule ->
                Surface(color = MaterialTheme.colorScheme.surfaceContainerLow, shape = groupShape(index, apps.size), modifier = Modifier.fillMaxWidth()) {
                    Row(Modifier.padding(start = 16.dp, end = 4.dp).heightIn(min = 64.dp), verticalAlignment = Alignment.CenterVertically) {
                        AppIcon(icons(rule.value))
                        Spacer(Modifier.width(12.dp))
                        Column(Modifier.weight(1f)) {
                            Text(labels[rule.value] ?: rule.value, style = MaterialTheme.typography.bodyLarge)
                            Text(rule.value, color = MaterialTheme.colorScheme.onSurfaceVariant)
                        }
                        ListTag(rule.list)
                        IconButton({ remove(rule) }) { Icon(GroupnIcons.Delete, Strings.remove(labels[rule.value] ?: rule.value)) }
                    }
                }
            }
        }
        TextButton(chooseApps, Modifier.padding(top = 4.dp)) { Text(Strings.CHOOSE_APPS) }
    }
}

@Composable
private fun AppIcon(icon: Drawable?) {
    val modifier = Modifier.size(40.dp)
    if (icon == null) {
        Box(modifier.background(MaterialTheme.colorScheme.surfaceContainerHighest, RoundedCornerShape(12.dp)))
    } else {
        val bitmap = remember(icon) { icon.toBitmap(96, 96).asImageBitmap() }
        Image(bitmap, null, modifier)
    }
}

/** Switching mode clears the chosen apps, so it asks first. */
@Composable
fun ModeSwitchDialog(mode: AppMode, count: Int, confirm: () -> Unit, cancel: () -> Unit) {
    AlertDialog(
        onDismissRequest = cancel,
        title = { Text(if (mode == AppMode.ALL_EXCEPT) Strings.SWITCH_TO_ALL_EXCEPT else Strings.SWITCH_TO_ONLY_THESE) },
        text = { Text(Strings.switchClears(count)) },
        confirmButton = { TextButton(confirm) { Text(Strings.SWITCH) } },
        dismissButton = { TextButton(cancel) { Text(Strings.CANCEL) } },
    )
}

/** Add or edit a rule: a domain, address, range or ports; a new one may be apps, through the picker. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun RuleSheet(
    form: RuleForm,
    hubs: List<HubRecord>,
    edit: ((RuleForm) -> RuleForm) -> Unit,
    save: () -> Unit,
    chooseApps: () -> Unit,
    close: () -> Unit,
) {
    val editing = form.editing
    ModalBottomSheet(onDismissRequest = close, sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)) {
        Column(
            Modifier.verticalScroll(rememberScrollState()).padding(start = 24.dp, end = 24.dp, bottom = 24.dp),
            verticalArrangement = Arrangement.spacedBy(14.dp),
        ) {
            Text(
                editing?.let { Strings.editRule(it.value) } ?: Strings.ADD_A_RULE,
                Modifier.semantics { heading() },
                style = MaterialTheme.typography.headlineSmall,
                fontWeight = FontWeight.SemiBold,
            )
            if (editing == null) {
                val kinds = listOf(Strings.DOMAIN_OR_ADDRESS, Strings.APP_RULE)
                SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth().heightIn(min = 48.dp).semantics { contentDescription = Strings.RULE_FOR }) {
                    kinds.forEachIndexed { index, kind ->
                        SegmentedButton(index == 0, { if (index == 1) { close(); chooseApps() } }, SegmentedButtonDefaults.itemShape(index, kinds.size), icon = {}) {
                            Text(kind)
                        }
                    }
                }
            }
            // The field keeps its own text: one that waits for the model loses the cursor's place.
            var value by remember { mutableStateOf(form.value) }
            OutlinedTextField(
                value,
                {
                    value = it
                    edit { form -> form.copy(value = it) }
                },
                label = { Text(Strings.RULE_VALUE) },
                isError = form.error != null,
                supportingText = {
                    Text(form.error ?: if (form.kind == RuleKind.PORTS) Strings.RULE_PORTS_NOTE else Strings.RULE_VALUE_HINT)
                },
                singleLine = true,
                keyboardOptions = KeyboardOptions(
                    capitalization = KeyboardCapitalization.None,
                    autoCorrectEnabled = false,
                    keyboardType = KeyboardType.Uri,
                ),
                modifier = Modifier.fillMaxWidth(),
            )
            if (form.kind == RuleKind.DOMAIN) {
                Row(
                    Modifier.fillMaxWidth().heightIn(min = 48.dp).toggleable(form.subdomains, role = Role.Switch) { edit { form -> form.copy(subdomains = it) } },
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(Strings.INCLUDE_SUBDOMAINS, Modifier.weight(1f), style = MaterialTheme.typography.bodyLarge)
                    Switch(form.subdomains, null)
                }
            }
            Column(Modifier.selectableGroup()) {
                Text(Strings.ADD_TO, fontWeight = FontWeight.SemiBold)
                listOf(RuleList.ALWAYS to Strings.ALWAYS_VIA_VPN, RuleList.NEVER to Strings.NEVER_VIA_VPN).forEach { (choice, label) ->
                    Row(
                        Modifier.fillMaxWidth().heightIn(min = 48.dp).selectable(choice == form.list, role = Role.RadioButton) { edit { it.copy(list = choice) } },
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        RadioButton(choice == form.list, null)
                        Spacer(Modifier.width(16.dp))
                        Text(label)
                    }
                }
            }
            val through = form.through(hubs)
            if (through.isNotEmpty()) ThroughField(through, form.hub) { hub -> edit { it.copy(hub = hub) } }
            Button(save, Modifier.fillMaxWidth().heightIn(min = 56.dp), enabled = form.canSave) {
                Text(if (editing == null) Strings.ADD_RULE else Strings.SAVE_RULE)
            }
        }
    }
}

/** The hub an *always* rule goes through, with what that means while the hub is off or down. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun ThroughField(options: List<ThroughOption>, hub: String?, pick: (String?) -> Unit) {
    var open by remember { mutableStateOf(false) }
    val chosen = options.firstOrNull { it.hub == hub } ?: options.first()
    ExposedDropdownMenuBox(open, { open = it }) {
        OutlinedTextField(
            chosen.label,
            {},
            readOnly = true,
            label = { Text(Strings.THROUGH) },
            trailingIcon = { Icon(GroupnIcons.Expand, null) },
            supportingText = chosen.note?.let { note -> { Text(note) } },
            modifier = Modifier.fillMaxWidth().menuAnchor(ExposedDropdownMenuAnchorType.PrimaryNotEditable),
        )
        ExposedDropdownMenu(open, { open = false }) {
            options.forEach { option ->
                val isChosen = option == chosen
                DropdownMenuItem(
                    text = { Text(option.label) },
                    onClick = {
                        open = false
                        pick(option.hub)
                    },
                    leadingIcon = { if (isChosen) Icon(GroupnIcons.Check, null, Modifier.size(18.dp)) else Spacer(Modifier.size(18.dp)) },
                    modifier = Modifier.semantics { selected = isChosen },
                )
            }
        }
    }
}

/** Choose apps: search, every installed app with a box, system apps on request. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun AppPickerScreen(
    mode: AppMode,
    apps: List<InstalledApp>?,
    chosen: Set<String>,
    query: String,
    showSystem: Boolean,
    icons: (String) -> Drawable?,
    search: (String) -> Unit,
    toggle: (String) -> Unit,
    setShowSystem: (Boolean) -> Unit,
    save: () -> Unit,
    close: () -> Unit,
) {
    Scaffold(
        topBar = {
            TopAppBar(
                title = { Text(if (mode == AppMode.ALL_EXCEPT) Strings.APPS_THAT_GO_DIRECT else Strings.APPS_THAT_USE_THE_VPN, Modifier.semantics { heading() }) },
                navigationIcon = { IconButton(close) { Icon(GroupnIcons.Close, Strings.CLOSE) } },
                actions = { Button(save, Modifier.padding(end = 12.dp)) { Text(Strings.SAVE) } },
            )
        },
    ) { padding ->
        Column(Modifier.fillMaxSize().padding(padding).padding(horizontal = 16.dp)) {
            SearchField(query, Strings.APP_SEARCH_HINT, Strings.SEARCH_APPS, search)
            Text(Strings.chosenCount(chosen.size), Modifier.padding(8.dp), color = MaterialTheme.colorScheme.onSurfaceVariant)
            if (apps == null) {
                Placeholder(Strings.LOADING)
            } else {
                LazyColumn(Modifier.weight(1f)) {
                    items(AppPickerModel.visible(apps, chosen, query, showSystem), key = { it.packageName }) { app ->
                        Row(
                            Modifier
                                .fillMaxWidth()
                                .heightIn(min = 64.dp)
                                .toggleable(app.packageName in chosen, role = Role.Checkbox) { toggle(app.packageName) }
                                .padding(horizontal = 8.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            AppIcon(icons(app.packageName))
                            Spacer(Modifier.width(16.dp))
                            Column(Modifier.weight(1f)) {
                                Text(app.label, style = MaterialTheme.typography.bodyLarge)
                                Text(app.packageName, color = MaterialTheme.colorScheme.onSurfaceVariant)
                            }
                            Checkbox(app.packageName in chosen, null)
                        }
                    }
                }
            }
            HorizontalDivider()
            Row(
                Modifier.fillMaxWidth().heightIn(min = 56.dp).toggleable(showSystem, role = Role.Switch) { setShowSystem(it) }.padding(horizontal = 8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(Strings.SHOW_SYSTEM_APPS, Modifier.weight(1f), style = MaterialTheme.typography.bodyLarge)
                Switch(showSystem, null)
            }
        }
    }
}
