package tech.mehran.groupn.ui

import android.graphics.drawable.Drawable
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
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.Checkbox
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ExtendedFloatingActionButton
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
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.core.graphics.drawable.toBitmap
import tech.mehran.groupn.Strings
import tech.mehran.groupn.ui.theme.LocalTunnelColors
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

@Composable
fun AddRuleButton(add: () -> Unit) {
    ExtendedFloatingActionButton(
        onClick = add,
        icon = { Icon(GroupnIcons.Plus, null) },
        text = { Text(Strings.ADD_RULE) },
        shape = RoundedCornerShape(20.dp),
    )
}

/** The Always or Never tag: teal and solid for Always, grey and dashed for Never. */
@Composable
private fun ListTag(list: RuleList) {
    val tunnel = LocalTunnelColors.current
    val always = list == RuleList.ALWAYS
    val color = if (always) tunnel.tunnel else tunnel.direct
    Row(
        Modifier
            .border(1.dp, color, RoundedCornerShape(12.dp))
            .padding(horizontal = 8.dp, vertical = 2.dp)
            .clearAndSetSemantics { contentDescription = if (always) Strings.ALWAYS_TAG else Strings.NEVER_TAG },
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(Modifier.width(14.dp).height(2.dp).background(color))
        Spacer(Modifier.width(6.dp))
        Text(if (always) Strings.ALWAYS else Strings.NEVER, style = MaterialTheme.typography.labelMedium, color = color, fontWeight = FontWeight.SemiBold)
    }
}

/**
 * The Rules tab: the chips, the domain and address rules, then the app mode and the apps in it;
 * with no rule at all, the canvas's "No rules yet".
 */
@Composable
fun RulesTab(
    rules: List<RuleRecord>,
    filter: RuleFilter,
    mode: AppMode,
    labels: Map<String, String>,
    icons: (String) -> Drawable?,
    show: (RuleFilter) -> Unit,
    remove: (RuleRecord) -> Unit,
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
            AppModeBlock(mode, emptyList(), labels, icons, pickMode, chooseApps, remove)
        }
        return
    }
    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(horizontal = 16.dp)) {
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
                domains.forEachIndexed { index, rule -> DomainRow(rule, rules, groupShape(index, domains.size), remove) }
            }
        }
        AppModeBlock(mode, RulesModel.apps(shown), labels, icons, pickMode, chooseApps, remove)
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
private fun DomainRow(rule: RuleRecord, all: List<RuleRecord>, shape: RoundedCornerShape, remove: (RuleRecord) -> Unit) {
    Surface(color = MaterialTheme.colorScheme.surfaceContainerLow, shape = shape, modifier = Modifier.fillMaxWidth()) {
        Row(Modifier.padding(start = 16.dp, end = 4.dp).heightIn(min = 64.dp), verticalAlignment = Alignment.CenterVertically) {
            ListTag(rule.list)
            Spacer(Modifier.width(12.dp))
            Column(Modifier.weight(1f)) {
                Text(rule.value, style = MaterialTheme.typography.bodyLarge)
                Text(RulesModel.note(rule, all), color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
            IconButton({ remove(rule) }) { Icon(GroupnIcons.Delete, Strings.remove(rule.value)) }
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

/** Add a rule: a domain or address, or apps through the picker. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun AddRuleSheet(add: (RuleList, String, Boolean, (String?) -> Unit) -> Unit, chooseApps: () -> Unit, close: () -> Unit) {
    var value by remember { mutableStateOf("") }
    var subdomains by remember { mutableStateOf(true) }
    var list by remember { mutableStateOf(RuleList.ALWAYS) }
    var error by remember { mutableStateOf<String?>(null) }
    ModalBottomSheet(onDismissRequest = close) {
        Column(
            Modifier.verticalScroll(rememberScrollState()).padding(start = 24.dp, end = 24.dp, bottom = 24.dp),
            verticalArrangement = Arrangement.spacedBy(14.dp),
        ) {
            Text(Strings.ADD_A_RULE, Modifier.semantics { heading() }, style = MaterialTheme.typography.headlineSmall, fontWeight = FontWeight.SemiBold)
            val kinds = listOf(Strings.DOMAIN_OR_ADDRESS, Strings.APP_RULE)
            SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth().heightIn(min = 48.dp).semantics { contentDescription = Strings.RULE_FOR }) {
                kinds.forEachIndexed { index, kind ->
                    SegmentedButton(index == 0, { if (index == 1) { close(); chooseApps() } }, SegmentedButtonDefaults.itemShape(index, kinds.size), icon = {}) {
                        Text(kind)
                    }
                }
            }
            OutlinedTextField(
                value,
                { value = it; error = null },
                label = { Text(Strings.DOMAIN_OR_ADDRESS) },
                isError = error != null,
                supportingText = error?.let { message -> { Text(message) } },
                singleLine = true,
                modifier = Modifier.fillMaxWidth(),
            )
            Row(
                Modifier.fillMaxWidth().heightIn(min = 48.dp).toggleable(subdomains, role = Role.Switch) { subdomains = it },
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(Strings.INCLUDE_SUBDOMAINS, Modifier.weight(1f), style = MaterialTheme.typography.bodyLarge)
                Switch(subdomains, null)
            }
            Column(Modifier.selectableGroup()) {
                Text(Strings.ADD_TO, fontWeight = FontWeight.SemiBold)
                listOf(RuleList.ALWAYS to Strings.ALWAYS_VIA_VPN, RuleList.NEVER to Strings.NEVER_VIA_VPN).forEach { (choice, label) ->
                    Row(
                        Modifier.fillMaxWidth().heightIn(min = 48.dp).selectable(choice == list, role = Role.RadioButton) { list = choice },
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        RadioButton(choice == list, null)
                        Spacer(Modifier.width(16.dp))
                        Text(label)
                    }
                }
            }
            Button(
                { add(list, value, subdomains) { refusal -> if (refusal == null) close() else error = refusal } },
                Modifier.fillMaxWidth().heightIn(min = 56.dp),
                enabled = value.isNotBlank(),
            ) { Text(Strings.ADD_RULE) }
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
