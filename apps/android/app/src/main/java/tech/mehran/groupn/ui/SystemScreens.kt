package tech.mehran.groupn.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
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
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Checkbox
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.produceState
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import tech.mehran.groupn.Strings
import tech.mehran.groupn.vpn.NetworkChoice
import tech.mehran.groupn.vpn.NetworkNow

/** The network as the Network card and page name it. */
fun networkName(now: NetworkNow): String = when (now) {
    is NetworkNow.Wifi -> now.name ?: Strings.WIFI
    NetworkNow.Mobile -> Strings.MOBILE_DATA
    NetworkNow.Other -> Strings.OTHER_NETWORK
    NetworkNow.None -> Strings.NO_NETWORK
}

/** The Status tab's Network card for `now`; paused when off on a network not chosen. */
fun networkCard(now: NetworkNow, paused: Boolean): NetworkCard =
    NetworkCard(networkName(now), if (paused) Strings.NOT_ONE_OF_YOURS else Strings.TUNNEL_AND_DIRECT)

/** The Status tab's rules line while paused: which networks GrouPN runs on. */
fun runsOnLine(choice: NetworkChoice): String {
    val names = choice.wifi.sorted() + if (choice.mobile) listOf(Strings.MOBILE_DATA) else emptyList()
    return Strings.runsOn(names)
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun Page(title: String, back: () -> Unit, content: @Composable () -> Unit) {
    Scaffold(
        topBar = {
            TopAppBar(title = { Text(title, Modifier.semantics { heading() }) }, navigationIcon = { IconButton(back) { Icon(GroupnIcons.Back, Strings.BACK) } })
        },
    ) { padding ->
        Column(
            Modifier.fillMaxSize().padding(padding).verticalScroll(rememberScrollState()).padding(horizontal = 16.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) { content() }
    }
}

/**
 * Network: the network now, and "Use GrouPN on" all networks or only those chosen. Choosing a
 * Wi-Fi name asks for location first (`needsLocation`), since Android shows names only with it.
 */
@Composable
fun NetworkScreen(
    now: NetworkNow,
    choice: NetworkChoice,
    seen: List<Pair<String, Long>>,
    needsLocation: Boolean,
    change: (NetworkChoice) -> Unit,
    askLocation: () -> Unit,
    back: () -> Unit,
) {
    Page(Strings.NETWORK, back) {
        Surface(color = MaterialTheme.colorScheme.surfaceContainerHigh, shape = RoundedCornerShape(24.dp), modifier = Modifier.fillMaxWidth()) {
            Row(Modifier.padding(horizontal = 20.dp).heightIn(min = 80.dp), verticalAlignment = Alignment.CenterVertically) {
                Icon(GroupnIcons.Wifi, null)
                Spacer(Modifier.width(16.dp))
                Column {
                    Text(networkName(now), style = MaterialTheme.typography.titleLarge)
                    Text(
                        if (choice.allows(now)) Strings.IN_USE_TUNNEL_AND_DIRECT else Strings.NOT_ONE_OF_YOURS,
                        fontWeight = FontWeight.SemiBold,
                    )
                }
            }
        }
        Surface(color = MaterialTheme.colorScheme.surfaceContainerLow, shape = RoundedCornerShape(24.dp), modifier = Modifier.fillMaxWidth()) {
            Column(Modifier.padding(vertical = 8.dp).selectableGroup()) {
                Text(Strings.USE_GROUPN_ON, Modifier.padding(start = 20.dp, top = 12.dp, bottom = 4.dp), fontWeight = FontWeight.SemiBold, color = MaterialTheme.colorScheme.primary)
                listOf(false to Strings.ALL_NETWORKS, true to Strings.ONLY_THESE_NETWORKS).forEach { (only, label) ->
                    Row(
                        Modifier
                            .fillMaxWidth()
                            .heightIn(min = 56.dp)
                            .selectable(choice.onlyChosen == only, role = Role.RadioButton) { change(choice.copy(onlyChosen = only)) }
                            .padding(horizontal = 20.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        RadioButton(choice.onlyChosen == only, null)
                        Spacer(Modifier.width(16.dp))
                        Text(label, style = MaterialTheme.typography.bodyLarge)
                    }
                }
                if (choice.onlyChosen) {
                    Column(Modifier.padding(start = 52.dp, end = 12.dp).semantics { contentDescription = Strings.NETWORKS_GROUPN_RUNS_ON }) {
                        val current = (now as? NetworkNow.Wifi)?.name
                        val names = (listOfNotNull(current) + choice.wifi + seen.map { it.first }).distinct()
                        names.forEach { name ->
                            val at = seen.firstOrNull { it.first == name }?.second
                            NetworkRow(
                                name,
                                if (name == current) Strings.NOW else at?.let { Strings.seenAgo(it / 1000, System.currentTimeMillis() / 1000) },
                                name in choice.wifi,
                            ) { on -> change(choice.copy(wifi = if (on) choice.wifi + name else choice.wifi - name)) }
                        }
                        NetworkRow(Strings.MOBILE_DATA, if (now == NetworkNow.Mobile) Strings.NOW else null, choice.mobile) { on ->
                            change(choice.copy(mobile = on))
                        }
                    }
                    if (needsLocation) {
                        Column(Modifier.padding(horizontal = 20.dp, vertical = 8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                            Text(Strings.LOCATION_FOR_NAMES, color = MaterialTheme.colorScheme.onSurfaceVariant)
                            FilledTonalButton(askLocation) { Text(Strings.ALLOW_LOCATION) }
                        }
                    }
                }
            }
        }
        Text(Strings.NETWORK_FOOTNOTE, Modifier.padding(horizontal = 4.dp), color = MaterialTheme.colorScheme.onSurfaceVariant)
    }
}

@Composable
private fun NetworkRow(name: String, note: String?, checked: Boolean, toggle: (Boolean) -> Unit) {
    Row(
        Modifier.fillMaxWidth().heightIn(min = 48.dp).toggleable(checked, role = Role.Checkbox, onValueChange = toggle),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Checkbox(checked, null)
        Spacer(Modifier.width(12.dp))
        Text(name, Modifier.weight(1f))
        note?.let { Text(it, style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant) }
    }
}

/** One row of the Diagnostics table. */
data class Detail(val label: String, val value: String, val mono: Boolean = false)

/** Diagnostics: technical terms allowed (the canvas's More board), Copy details and Share logs. */
@Composable
fun DiagnosticsScreen(details: List<Detail>, copy: () -> Unit, share: () -> Unit, sharing: Boolean, back: () -> Unit) {
    Page(Strings.DIAGNOSTICS, back) {
        Surface(color = MaterialTheme.colorScheme.surfaceContainerLow, shape = RoundedCornerShape(24.dp), modifier = Modifier.fillMaxWidth()) {
            Column(Modifier.padding(horizontal = 20.dp, vertical = 12.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
                details.forEach { detail ->
                    Row(Modifier.fillMaxWidth().semantics(mergeDescendants = true) {}) {
                        Text(detail.label, Modifier.weight(1f), color = MaterialTheme.colorScheme.onSurfaceVariant)
                        Text(
                            detail.value,
                            Modifier.weight(1f),
                            style = if (detail.mono) tech.mehran.groupn.ui.theme.AddressStyle.copy(fontSize = MaterialTheme.typography.bodyMedium.fontSize) else MaterialTheme.typography.bodyMedium,
                        )
                    }
                }
            }
        }
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            FilledTonalButton(copy, Modifier.weight(1f).heightIn(min = 56.dp)) { Text(Strings.COPY_DETAILS) }
            FilledTonalButton(share, Modifier.weight(1f).heightIn(min = 56.dp), enabled = !sharing) { Text(Strings.SHARE_LOGS) }
        }
    }
}

/**
 * Settings: always-on and lockdown as Android has them, the networks, the alerts, `localNetwork`
 * (a [LocalNetworkSection]), and `updates`, which each build of the app brings itself.
 */
@Composable
fun SettingsScreen(
    alwaysOn: AlwaysOn?,
    choice: NetworkChoice,
    alerts: Boolean,
    back: () -> Unit,
    openVpnSettings: () -> Unit,
    openNetwork: () -> Unit,
    setAlerts: (Boolean) -> Unit,
    version: String?,
    openLicenses: () -> Unit,
    localNetwork: @Composable () -> Unit,
    updates: @Composable () -> Unit,
) {
    Page(Strings.SETTINGS, back) {
        KeepOnSection(alwaysOn, openVpnSettings)
        SectionTitle(Strings.NETWORKS_AND_ALERTS)
        Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
            Surface(onClick = openNetwork, color = MaterialTheme.colorScheme.surfaceContainerLow, shape = groupShape(0, 2), modifier = Modifier.fillMaxWidth()) {
                Row(Modifier.padding(horizontal = 20.dp).heightIn(min = 72.dp), verticalAlignment = Alignment.CenterVertically) {
                    Column(Modifier.weight(1f)) {
                        Text(Strings.USE_GROUPN_ON, style = MaterialTheme.typography.bodyLarge)
                        Text(if (choice.onlyChosen) Strings.joinNames(choice.wifi.sorted() + if (choice.mobile) listOf(Strings.MOBILE_DATA) else emptyList()) else Strings.ALL_NETWORKS, color = MaterialTheme.colorScheme.onSurfaceVariant)
                    }
                    Icon(GroupnIcons.Chevron, null, Modifier.size(20.dp))
                }
            }
            Surface(color = MaterialTheme.colorScheme.surfaceContainerLow, shape = groupShape(1, 2), modifier = Modifier.fillMaxWidth()) {
                Row(
                    Modifier.toggleable(alerts, role = Role.Switch, onValueChange = setAlerts).padding(horizontal = 20.dp).heightIn(min = 72.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Column(Modifier.weight(1f)) {
                        Text(Strings.ALERT_WHEN_DOWN, style = MaterialTheme.typography.bodyLarge)
                        Text(Strings.AND_WHEN_BACK, color = MaterialTheme.colorScheme.onSurfaceVariant)
                    }
                    androidx.compose.material3.Switch(alerts, null)
                }
            }
        }
        localNetwork()
        SectionTitle(Strings.UPDATES)
        updates()
        SectionTitle(Strings.ABOUT)
        Surface(onClick = openLicenses, color = MaterialTheme.colorScheme.surfaceContainerLow, shape = RoundedCornerShape(24.dp), modifier = Modifier.fillMaxWidth()) {
            Row(Modifier.padding(horizontal = 20.dp).heightIn(min = 72.dp), verticalAlignment = Alignment.CenterVertically) {
                Column(Modifier.weight(1f)) {
                    Text(Strings.OPEN_SOURCE_LICENSES, style = MaterialTheme.typography.bodyLarge)
                    Text(Strings.OPEN_SOURCE_LICENSES_BODY, color = MaterialTheme.colorScheme.onSurfaceVariant)
                }
                Icon(GroupnIcons.Chevron, null, Modifier.size(20.dp))
            }
        }
        Text(Strings.version(version), Modifier.padding(horizontal = 4.dp, vertical = 8.dp), color = MaterialTheme.colorScheme.onSurfaceVariant)
    }
}

/** The bundled third-party notices, written by `packaging/notices/notices.sh android`. */
const val NOTICES = "THIRD-PARTY-NOTICES.txt"

/**
 * Open-source licenses: the notices file, in paragraphs so a long file scrolls lazily. `load`
 * reads it off the main thread; null when it cannot be read.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun LicensesScreen(load: suspend () -> String?, back: () -> Unit) {
    val text by produceState<Loaded<List<String>>>(Loaded.Loading) {
        value = load()?.let { notices -> Loaded.Ready(notices.split(Regex("\n\\s*\n")).filter(String::isNotBlank)) } ?: Loaded.Failed(Strings.LICENSES_UNREADABLE, offline = false)
    }
    Scaffold(
        topBar = {
            TopAppBar(title = { Text(Strings.OPEN_SOURCE_LICENSES, Modifier.semantics { heading() }) }, navigationIcon = { IconButton(back) { Icon(GroupnIcons.Back, Strings.BACK) } })
        },
    ) { padding ->
        when (val shown = text) {
            Loaded.Loading -> Unit
            is Loaded.Failed -> Text(shown.message, Modifier.padding(padding).padding(16.dp))
            is Loaded.Ready -> LazyColumn(
                Modifier.fillMaxSize().padding(padding),
                contentPadding = PaddingValues(16.dp),
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                items(shown.value) { paragraph -> Text(paragraph, style = MaterialTheme.typography.bodySmall) }
            }
        }
    }
}

/** Android allows one VPN at a time; another app holds always-on. `name` when it is known. */
@Composable
fun AnotherVpnDialog(name: String?, openVpnSettings: () -> Unit, cancel: () -> Unit) {
    AlertDialog(
        onDismissRequest = cancel,
        title = { Text(Strings.anotherVpnTitle(name)) },
        text = { Text(Strings.anotherVpnBody(name)) },
        confirmButton = { TextButton(openVpnSettings) { Text(Strings.OPEN_VPN_SETTINGS) } },
        dismissButton = { TextButton(cancel) { Text(Strings.CANCEL) } },
    )
}
