package tech.mehran.groupn.ui

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Canvas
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
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.RadioButton
import androidx.compose.material3.SuggestionChip
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.PathEffect
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import tech.mehran.groupn.Strings
import tech.mehran.groupn.ui.theme.AddressStyle
import tech.mehran.groupn.ui.theme.LocalTunnelColors
import uniffi.mobile_core.ExitRoute
import uniffi.mobile_core.Profile
import uniffi.mobile_core.Selection
import uniffi.mobile_core.Status

/** The Status tab's top bar menu (M4.0's 2a; no Admin on the phone, M4.3). */
@Composable
fun StatusMenu(openHubs: () -> Unit, openImport: () -> Unit, openDiagnostics: () -> Unit, openSettings: () -> Unit) {
    var menu by remember { mutableStateOf(false) }
    Box {
        IconButton({ menu = true }) { Icon(GroupnIcons.More, Strings.MORE_OPTIONS) }
        DropdownMenu(menu, { menu = false }) {
            DropdownMenuItem({ Text(Strings.HUBS) }, { menu = false; openHubs() })
            DropdownMenuItem({ Text(Strings.IMPORT_BUNDLE) }, { menu = false; openImport() })
            DropdownMenuItem({ Text(Strings.DIAGNOSTICS) }, { menu = false; openDiagnostics() })
            HorizontalDivider()
            DropdownMenuItem({ Text(Strings.SETTINGS) }, { menu = false; openSettings() })
        }
    }
}

/** What the Status tab's Network card says: the network's name and what it carries. */
data class NetworkCard(val name: String, val note: String)

/**
 * The Status tab: the hero, the profile buttons, the hubs where there are several, my address,
 * the exit route and network cards, and the rules line.
 */
@Composable
fun StatusTab(
    status: Status,
    text: StatusText,
    error: String?,
    network: NetworkCard,
    rulesLine: String,
    toggle: () -> Unit,
    pick: (Profile) -> Unit,
    openHubs: () -> Unit,
    openExit: () -> Unit,
    openAddress: () -> Unit,
    openNetwork: () -> Unit,
    editRules: () -> Unit,
) {
    Column(
        Modifier
            .fillMaxSize()
            .verticalScroll(rememberScrollState())
            .padding(horizontal = 16.dp),
    ) {
        Hero(text, toggle)
        Spacer(Modifier.height(16.dp))
        val busy = text.kind == HeroKind.CONNECTING
        Box(Modifier.semantics { contentDescription = text.profileLabel }) {
            ProfileButtons(status.selection?.profile, enabled = !busy && status.selection != null, pick)
        }
        Spacer(Modifier.height(12.dp))
        text.hubs?.let {
            HubsCard(it, openHubs)
            Spacer(Modifier.height(2.dp))
        }
        status.address?.let { AddressCard(text.addressLabel, it, isFirst = text.hubs == null, openAddress) }
        Spacer(Modifier.height(2.dp))
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(2.dp)) {
            status.selection?.let { selection ->
                InfoCard(
                    Strings.EXIT_ROUTE,
                    StatusText.exitName(selection.exit),
                    null,
                    RoundedCornerShape(8.dp, 8.dp, 8.dp, 24.dp),
                    openExit,
                    Modifier.weight(1f),
                )
            }
            InfoCard(
                Strings.NETWORK,
                network.name,
                network.note,
                RoundedCornerShape(8.dp, 8.dp, 24.dp, 8.dp),
                openNetwork,
                Modifier.weight(1f),
            )
        }
        Row(Modifier.padding(start = 4.dp, top = 4.dp, bottom = 16.dp), verticalAlignment = Alignment.CenterVertically) {
            Text(rulesLine, Modifier.weight(1f), color = MaterialTheme.colorScheme.onSurfaceVariant)
            TextButton(editRules, Modifier.heightIn(min = 48.dp)) { Text(Strings.EDIT_RULES, fontWeight = FontWeight.SemiBold) }
        }
        error?.let { Text(it, Modifier.padding(bottom = 16.dp), color = LocalTunnelColors.current.down) }
    }
}

/** How many hubs are connected and which can't be reached, with the way to the Hubs page. */
@Composable
private fun HubsCard(hubs: HubsSummary, manage: () -> Unit) {
    val down = LocalTunnelColors.current.down
    Surface(color = MaterialTheme.colorScheme.surfaceContainerLow, shape = groupShape(0, 2), modifier = Modifier.fillMaxWidth()) {
        Row(Modifier.padding(start = 20.dp, end = 8.dp, top = 8.dp, bottom = 8.dp).heightIn(min = 48.dp), verticalAlignment = Alignment.CenterVertically) {
            Column(Modifier.weight(1f)) {
                Column(Modifier.semantics(mergeDescendants = true) {}) {
                    Text(Strings.HUBS, style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                    Text(hubs.count, style = MaterialTheme.typography.titleMedium)
                }
                hubs.problem?.let { problem ->
                    Row(Modifier.semantics(mergeDescendants = true) { liveRegion = LiveRegionMode.Polite }, verticalAlignment = Alignment.CenterVertically) {
                        Icon(GroupnIcons.Warning, null, Modifier.size(14.dp), tint = down)
                        Spacer(Modifier.width(4.dp))
                        Text(problem, style = MaterialTheme.typography.labelMedium, color = down)
                    }
                }
            }
            Spacer(Modifier.width(8.dp))
            FilledTonalButton(manage) { Text(Strings.MANAGE_HUBS) }
        }
    }
}

@Composable
private fun InfoCard(label: String, value: String, note: String?, shape: RoundedCornerShape, open: () -> Unit, modifier: Modifier) {
    Surface(
        onClick = open,
        color = MaterialTheme.colorScheme.surfaceContainerLow,
        shape = shape,
        modifier = modifier.heightIn(min = 84.dp),
    ) {
        Column(Modifier.padding(start = 20.dp, end = 16.dp, top = 14.dp, bottom = 14.dp)) {
            Text(label, style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
            Text(value, style = MaterialTheme.typography.titleMedium)
            note?.let { Text(it, style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant) }
        }
    }
}

/** The exit route sheet: REALITY, or the CDN fallback where the server has it. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ExitSheet(selection: Selection, exits: List<ExitRoute>, pick: (ExitRoute) -> Unit, close: () -> Unit) {
    ModalBottomSheet(onDismissRequest = close) {
        Column(Modifier.padding(bottom = 24.dp)) {
            Text(Strings.EXIT_ROUTE, Modifier.padding(horizontal = 24.dp).semantics { heading() }, style = MaterialTheme.typography.headlineSmall, fontWeight = FontWeight.SemiBold)
            Text(Strings.EXIT_ROUTE_BODY, Modifier.padding(start = 24.dp, end = 24.dp, top = 4.dp, bottom = 8.dp), color = MaterialTheme.colorScheme.onSurfaceVariant)
            Column(Modifier.selectableGroup()) {
                listOf(ExitRoute.REALITY, ExitRoute.CDN).forEach { exit ->
                    val available = exit in exits
                    Row(
                        Modifier
                            .fillMaxWidth()
                            .heightIn(min = 72.dp)
                            .selectable(exit == selection.exit, enabled = available, role = Role.RadioButton) { pick(exit) }
                            .padding(horizontal = 24.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        RadioButton(exit == selection.exit, null, enabled = available)
                        Spacer(Modifier.width(16.dp))
                        Column {
                            Text(StatusText.exitName(exit), style = MaterialTheme.typography.bodyLarge)
                            Text(
                                when {
                                    exit == ExitRoute.REALITY -> Strings.EXIT_REALITY_BODY
                                    available -> Strings.EXIT_CDN_BODY
                                    else -> Strings.EXIT_CDN_MISSING
                                },
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        }
                    }
                }
            }
            FilledTonalButton(close, Modifier.padding(horizontal = 24.dp, vertical = 8.dp).fillMaxWidth().heightIn(min = 56.dp)) {
                Text(Strings.DONE)
            }
        }
    }
}

/** The Change my address sheet (the canvas's routing board). */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun AddressSheet(change: AddressChange, close: () -> Unit) {
    val input by change.input.collectAsStateWithLifecycle()
    val free by change.free.collectAsStateWithLifecycle()
    val error by change.error.collectAsStateWithLifecycle()
    val busy by change.busy.collectAsStateWithLifecycle()
    val moved by change.moved.collectAsStateWithLifecycle()
    LaunchedEffect(moved) { if (moved != null) close() }
    ModalBottomSheet(onDismissRequest = close) {
        Column(
            Modifier.verticalScroll(rememberScrollState()).padding(start = 24.dp, end = 24.dp, bottom = 24.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Text(Strings.CHANGE_MY_ADDRESS, Modifier.semantics { heading() }, style = MaterialTheme.typography.headlineSmall, fontWeight = FontWeight.SemiBold)
            Text(Strings.addressIntro(change.current), color = MaterialTheme.colorScheme.onSurfaceVariant)
            OutlinedTextField(
                value = input,
                onValueChange = change::type,
                label = { Text(Strings.NEW_ADDRESS) },
                prefix = { Text(change.prefix, style = AddressStyle) },
                textStyle = AddressStyle,
                isError = error != null,
                supportingText = error?.let { message -> { Text(message) } },
                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
                singleLine = true,
                modifier = Modifier.fillMaxWidth(),
            )
            if (free.isNotEmpty()) {
                Text(Strings.FREE_NUMBERS, style = MaterialTheme.typography.labelLarge)
                Row(Modifier.horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    free.forEach { host ->
                        SuggestionChip(onClick = { change.type(host.toString()) }, label = { Text(change.prefix + host, style = MaterialTheme.typography.labelLarge) })
                    }
                }
            }
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                FilledTonalButton(close, Modifier.weight(1f).heightIn(min = 56.dp)) { Text(Strings.CANCEL) }
                Button(change::submit, Modifier.weight(1f).heightIn(min = 56.dp), enabled = !busy) { Text(Strings.CHANGE_ADDRESS) }
            }
        }
    }
}

/** The circle button, the state and the route lines (the canvas's Expressive circle hero). */
@Composable
private fun Hero(text: StatusText, toggle: () -> Unit) {
    val tunnel = LocalTunnelColors.current
    val scheme = MaterialTheme.colorScheme
    val (background, content, border) = when (text.kind) {
        HeroKind.CONNECTED -> Triple(tunnel.tunnel, tunnel.onTunnel, null)
        HeroKind.CONNECTING -> Triple(scheme.surface, tunnel.tunnel, BorderStroke(4.dp, tunnel.tunnel))
        HeroKind.DOWN -> Triple(tunnel.downContainer, tunnel.down, BorderStroke(3.dp, tunnel.down))
        HeroKind.OFF, HeroKind.OFF_RULES -> Triple(scheme.onSurface, scheme.surface, null)
    }
    Column(Modifier.fillMaxWidth().padding(top = 12.dp), horizontalAlignment = Alignment.CenterHorizontally) {
        Surface(
            onClick = toggle,
            shape = CircleShape,
            color = background,
            contentColor = content,
            border = border,
            modifier = Modifier.size(152.dp),
        ) {
            Column(horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.Center) {
                Icon(if (text.kind == HeroKind.CONNECTING) GroupnIcons.Close else GroupnIcons.Power, null, Modifier.size(40.dp))
                Spacer(Modifier.height(8.dp))
                Text(text.button, fontWeight = FontWeight.SemiBold)
            }
        }
        Spacer(Modifier.height(12.dp))
        Column(
            Modifier.semantics { liveRegion = LiveRegionMode.Polite },
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            Text(
                text.title,
                style = MaterialTheme.typography.displaySmall,
                color = if (text.kind == HeroKind.DOWN) tunnel.down else scheme.onSurface,
                textAlign = TextAlign.Center,
            )
            Text(text.subtitle, color = scheme.onSurfaceVariant, textAlign = TextAlign.Center)
        }
        Spacer(Modifier.height(12.dp))
        Surface(
            color = scheme.surfaceContainerHigh,
            shape = RoundedCornerShape(28.dp),
            modifier = Modifier.fillMaxWidth().semantics(mergeDescendants = true) { contentDescription = text.routesLabel },
        ) {
            Column(Modifier.padding(horizontal = 20.dp, vertical = 16.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                text.routes.forEach { RouteRow(it) }
            }
        }
    }
}

@Composable
private fun RouteRow(line: RouteLine) {
    val tunnel = LocalTunnelColors.current
    val ink = MaterialTheme.colorScheme.onSurface
    val color = when (line.style) {
        LineStyle.THROUGH -> tunnel.tunnel
        LineStyle.DIRECT, LineStyle.PENDING -> tunnel.direct
        LineStyle.UNREACHABLE -> tunnel.down
        LineStyle.BYPASSED -> tunnel.bypassed
    }
    Row(verticalAlignment = Alignment.CenterVertically) {
        Canvas(Modifier.width(92.dp).height(12.dp)) {
            val unit = size.height / 12f
            drawCircle(ink, 6f * unit, Offset(6f * unit, 6f * unit))
            val effect = when (line.style) {
                LineStyle.DIRECT, LineStyle.BYPASSED -> PathEffect.dashPathEffect(floatArrayOf(8f * unit, 6f * unit))
                LineStyle.PENDING, LineStyle.UNREACHABLE -> PathEffect.dashPathEffect(floatArrayOf(2f * unit, 5f * unit))
                LineStyle.THROUGH -> null
            }
            val start = 22f * unit
            val end = start + 48f * unit
            drawLine(color, Offset(start, 6f * unit), Offset(end, 6f * unit), 4f * unit, StrokeCap.Butt, effect)
            val node = Offset(end + 10f * unit, 0f)
            val nodeSize = Size(12f * unit, 12f * unit)
            when (line.style) {
                LineStyle.THROUGH -> drawCircle(color, 6f * unit, Offset(node.x + 6f * unit, 6f * unit))
                LineStyle.BYPASSED -> drawRoundRect(color, node, nodeSize, CornerRadius(2f * unit))
                else -> drawCircle(color, 5f * unit, Offset(node.x + 6f * unit, 6f * unit), style = Stroke(2f * unit))
            }
        }
        Spacer(Modifier.width(10.dp))
        Text(line.label, style = MaterialTheme.typography.bodyMedium)
    }
}

/** My address with Copy; tapping the card opens Change my address. `isFirst` tops the group. */
@Composable
private fun AddressCard(label: String, address: String, isFirst: Boolean, change: () -> Unit) {
    val top = if (isFirst) 24.dp else 8.dp
    Surface(
        onClick = change,
        color = MaterialTheme.colorScheme.surfaceContainerLow,
        shape = RoundedCornerShape(top, top, 8.dp, 8.dp),
        modifier = Modifier.fillMaxWidth().semantics { onClick(Strings.CHANGE_MY_ADDRESS) { change(); true } },
    ) {
        Row(Modifier.padding(start = 20.dp, end = 8.dp).heightIn(min = 72.dp), verticalAlignment = Alignment.CenterVertically) {
            Column(Modifier.weight(1f)) {
                Text(label, style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                Text(address, style = AddressStyle)
            }
            CopyButton(address, Strings.copyThis(address))
        }
    }
}

/** Copy, then Copied: the canvas's tonal Copy button. */
@Composable
fun CopyButton(text: String, description: String, tonal: Boolean = true) {
    @Suppress("DEPRECATION")
    val clipboard = LocalClipboardManager.current
    var copied by remember(text) { mutableStateOf(false) }
    val label = if (copied) Strings.COPIED else Strings.COPY
    val modifier = Modifier.semantics {
        contentDescription = description
        if (copied) stateDescription = Strings.COPIED
    }
    val copy = { clipboard.setText(AnnotatedString(text)); copied = true }
    if (tonal) {
        FilledTonalButton(copy, modifier) { Text(label) }
    } else {
        OutlinedButton(copy, modifier) { Text(label) }
    }
}
