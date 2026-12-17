package tech.mehran.groupn.ui

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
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
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import tech.mehran.groupn.Strings
import tech.mehran.groupn.ui.theme.AddressStyle
import tech.mehran.groupn.ui.theme.LocalTunnelColors
import uniffi.mobile_core.Profile
import uniffi.mobile_core.Status

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun StatusScreen(
    status: Status,
    text: StatusText,
    error: String?,
    toggle: () -> Unit,
    pick: (Profile) -> Unit,
    openImport: () -> Unit,
    openSettings: () -> Unit,
) {
    var menu by remember { mutableStateOf(false) }
    Scaffold(
        topBar = {
            TopAppBar(
                title = { Text(Strings.APP) },
                actions = {
                    Box {
                        IconButton({ menu = true }) { Icon(GroupnIcons.More, Strings.MORE_OPTIONS) }
                        DropdownMenu(menu, { menu = false }) {
                            DropdownMenuItem({ Text(Strings.IMPORT_BUNDLE) }, { menu = false; openImport() })
                            HorizontalDivider()
                            DropdownMenuItem({ Text(Strings.SETTINGS) }, { menu = false; openSettings() })
                        }
                    }
                },
            )
        },
    ) { padding ->
        Column(
            Modifier
                .fillMaxSize()
                .padding(padding)
                .verticalScroll(rememberScrollState())
                .padding(horizontal = 16.dp),
        ) {
            Hero(text, toggle)
            Spacer(Modifier.height(16.dp))
            val busy = text.kind == HeroKind.CONNECTING
            Box(Modifier.semantics { contentDescription = Strings.CONNECT_WITH }) {
                ProfileButtons(status.selection?.profile, enabled = !busy && status.selection != null, pick)
            }
            Spacer(Modifier.height(12.dp))
            status.address?.let { AddressCard(it) }
            Spacer(Modifier.height(2.dp))
            status.selection?.let { selection ->
                Surface(
                    color = MaterialTheme.colorScheme.surfaceContainerLow,
                    shape = RoundedCornerShape(8.dp, 8.dp, 24.dp, 24.dp),
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Column(Modifier.padding(horizontal = 20.dp, vertical = 16.dp)) {
                        Text(Strings.EXIT_ROUTE, style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                        Text(StatusText.exitName(selection.exit), style = MaterialTheme.typography.titleMedium)
                    }
                }
            }
            Text(
                text.rulesLine,
                Modifier.padding(start = 4.dp, top = 12.dp, bottom = 16.dp),
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            error?.let { Text(it, Modifier.padding(bottom = 16.dp), color = LocalTunnelColors.current.down) }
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
            )
            Text(text.subtitle, color = scheme.onSurfaceVariant)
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

@Composable
private fun AddressCard(address: String) {
    @Suppress("DEPRECATION")
    val clipboard = LocalClipboardManager.current
    var copied by remember { mutableStateOf(false) }
    Surface(
        color = MaterialTheme.colorScheme.surfaceContainerLow,
        shape = RoundedCornerShape(24.dp, 24.dp, 8.dp, 8.dp),
        modifier = Modifier.fillMaxWidth(),
    ) {
        Row(Modifier.padding(start = 20.dp, end = 8.dp).height(72.dp), verticalAlignment = Alignment.CenterVertically) {
            Column(Modifier.weight(1f)) {
                Text(Strings.MY_ADDRESS, style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                Text(address, style = AddressStyle)
            }
            FilledTonalButton({ clipboard.setText(AnnotatedString(address)); copied = true }) {
                Text(if (copied) Strings.COPIED else Strings.COPY)
            }
        }
    }
}
