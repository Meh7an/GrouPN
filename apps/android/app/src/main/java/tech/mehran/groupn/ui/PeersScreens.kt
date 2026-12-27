package tech.mehran.groupn.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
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
import androidx.compose.foundation.lazy.itemsIndexed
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
import androidx.compose.material3.OutlinedButton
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
import androidx.compose.material3.TextField
import androidx.compose.material3.TextFieldDefaults
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.graphics.PathEffect
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.toggleableState
import androidx.compose.ui.state.ToggleableState
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import tech.mehran.groupn.Strings
import tech.mehran.groupn.ui.theme.AddressStyle
import tech.mehran.groupn.ui.theme.LocalTunnelColors
import kotlin.math.PI
import uniffi.mobile_core.DeviceListRecord
import uniffi.mobile_core.DeviceRecord
import uniffi.mobile_core.Level
import uniffi.mobile_core.LocalServiceRecord
import uniffi.mobile_core.PeerRecord
import uniffi.mobile_core.ServiceList
import uniffi.mobile_core.ServiceProtocol
import uniffi.mobile_core.ServiceReach
import uniffi.mobile_core.ServiceRecord
import uniffi.mobile_core.Status

/** The corners of row `index` of `count` in a grouped list: round at the group's ends. */
fun groupShape(index: Int, count: Int): RoundedCornerShape {
    val top = if (index == 0) 24.dp else 8.dp
    val bottom = if (index == count - 1) 24.dp else 8.dp
    return RoundedCornerShape(top, top, bottom, bottom)
}

/** Why a list is empty or could not be read, centred where the list would be. */
@Composable
fun Placeholder(text: String, action: String? = null, act: () -> Unit = {}) {
    Column(
        Modifier.fillMaxWidth().padding(horizontal = 24.dp, vertical = 48.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Text(text, style = MaterialTheme.typography.bodyLarge, color = MaterialTheme.colorScheme.onSurfaceVariant)
        action?.let { FilledTonalButton(act) { Text(it) } }
    }
}

@Composable
fun SectionTitle(text: String, modifier: Modifier = Modifier) {
    Text(
        text,
        modifier.padding(start = 8.dp, top = 12.dp, bottom = 4.dp).semantics { heading() },
        style = MaterialTheme.typography.titleSmall,
        color = MaterialTheme.colorScheme.primary,
    )
}

@Composable
fun SearchField(value: String, placeholder: String, description: String, change: (String) -> Unit) {
    TextField(
        value = value,
        onValueChange = change,
        placeholder = { Text(placeholder) },
        leadingIcon = { Icon(GroupnIcons.Search, null) },
        singleLine = true,
        shape = CircleShape,
        colors = TextFieldDefaults.colors(
            focusedIndicatorColor = androidx.compose.ui.graphics.Color.Transparent,
            unfocusedIndicatorColor = androidx.compose.ui.graphics.Color.Transparent,
        ),
        modifier = Modifier.fillMaxWidth().semantics { contentDescription = description },
    )
}

/** The online dot: filled teal when online, a grey ring when not, a dotted one when not known. */
@Composable
private fun PresenceDot(online: Boolean?, size: Int = 12) {
    val tunnel = LocalTunnelColors.current
    val modifier = Modifier.size(size.dp)
    when (online) {
        true -> Box(modifier.background(tunnel.tunnel, CircleShape))
        false -> Box(modifier.border(2.dp, tunnel.direct, CircleShape))
        null -> Box(
            modifier.drawBehind {
                val width = 2.dp.toPx()
                val radius = (this.size.minDimension - width) / 2
                val gap = (2 * PI * radius / RING_DOTS).toFloat()
                // Dashes of no length with round ends are dots.
                val dots = Stroke(width, cap = StrokeCap.Round, pathEffect = PathEffect.dashPathEffect(floatArrayOf(0f, gap)))
                drawCircle(tunnel.direct, radius, style = dots)
            },
        )
    }
}

/** How many dots make the ring of a device whose hub does not answer. */
private const val RING_DOTS = 9

/** Whose lists these are, on a phone with several hubs, and the way to the Hubs page. */
@Composable
private fun HubLine(text: String, link: String, openHubs: () -> Unit) {
    Row(Modifier.fillMaxWidth().padding(start = 8.dp), verticalAlignment = Alignment.CenterVertically) {
        Text(text, Modifier.weight(1f), color = MaterialTheme.colorScheme.onSurfaceVariant)
        TextButton(openHubs, Modifier.heightIn(min = 48.dp)) { Text(link) }
    }
}

/** "office can't be reached" and what that means for its peers, said once as it appears. */
@Composable
private fun HubNoticeLine(notice: HubNotice) {
    val ink = if (notice.isWarning) LocalTunnelColors.current.down else MaterialTheme.colorScheme.onSurface
    Row(
        Modifier.fillMaxWidth().padding(start = 8.dp, end = 8.dp, bottom = 16.dp)
            .semantics(mergeDescendants = true) { liveRegion = LiveRegionMode.Polite },
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Icon(if (notice.isWarning) GroupnIcons.Warning else GroupnIcons.Info, null, Modifier.size(20.dp), tint = ink)
        Column {
            Text(notice.title, color = ink, fontWeight = FontWeight.SemiBold)
            Text(notice.body, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
    }
}

/**
 * The Peers tab: search, then what a hub that is not listed as usual needs said, then each device
 * with its addresses, state and other names. `instead` stands in place of all that where no hub's
 * list can be read.
 */
@Composable
fun PeersTab(
    devices: Loaded<DeviceListRecord>,
    status: Status?,
    query: String,
    search: (String) -> Unit,
    openHubs: () -> Unit,
    open: (DeviceRecord) -> Unit,
    retry: () -> Unit,
    names: PeerNames = PeerNames.UNREAD,
    instead: (@Composable () -> Unit)? = null,
) {
    if (instead != null) {
        Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(horizontal = 16.dp)) { instead() }
        return
    }
    Column(Modifier.fillMaxSize().padding(horizontal = 16.dp)) {
        SearchField(query, Strings.peerSearchHint(status?.address), Strings.SEARCH_PEERS, search)
        val list = (devices as? Loaded.Ready)?.value
        val hub = Hubs.selectedName(status)
        if (hub == null) {
            Spacer(Modifier.height(12.dp))
        } else {
            val link = if (Hubs.areSeveralOn(status?.hubs.orEmpty())) Strings.MANAGE_HUBS else Strings.CHANGE_HUB
            HubLine(list?.let(Devices::countLine) ?: Strings.peersOf(hub), link, openHubs)
        }
        val notices = list?.let(Devices::notices).orEmpty()
        notices.forEach { HubNoticeLine(it) }
        val problem = (devices as? Loaded.Failed)?.let { if (it.offline) Devices.unread(status) else it.message }
        when {
            problem != null -> Placeholder(problem, Strings.TRY_AGAIN, retry)
            list == null || Devices.isWaiting(list) -> Placeholder(Strings.LOADING)
            else -> {
                val shown = Devices.visible(list, query, names)
                when {
                    shown.isNotEmpty() -> LazyColumn(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                        itemsIndexed(shown, key = { _, device -> device.addresses.first().let { "${it.hub} ${it.address}" } }) { index, device ->
                            val isLocal = LocalNetwork.isLocal(status, device.addresses.first())
                            val also = names.also(device, query)
                            PeerRow(device, Devices.addressLine(list, device), also, isLocal, groupShape(index, shown.size)) { open(device) }
                        }
                    }
                    list.devices.isNotEmpty() -> Placeholder(Strings.NO_MATCH)
                    // A notice says why there are none.
                    notices.isEmpty() -> Placeholder(Strings.NO_PEERS)
                }
            }
        }
    }
}

/**
 * A device's row; `addresses` is its line of addresses with their hubs, null where hubs go unnamed,
 * and `also` its other names, which a screen reader takes right after the first.
 */
@Composable
private fun PeerRow(device: DeviceRecord, addresses: String?, also: String?, local: Boolean, shape: RoundedCornerShape, open: () -> Unit) {
    val muted = MaterialTheme.colorScheme.onSurfaceVariant
    val kind = Devices.kindName(device.kind)
    val state = if (addresses == null) {
        Strings.peerLine(device.addresses.first().address, Devices.presence(device.online, device.lastSeen), kind, local)
    } else {
        Strings.peerLine(null, Devices.presenceFirst(device), kind, local)
    }
    val subnets = device.addresses.flatMap { it.subnets }.distinct().takeIf { it.isNotEmpty() }?.let(Strings::publishes)
    val spoken = also?.let { Strings.spoken(listOfNotNull(device.name, it, addresses, state, subnets)) }
    Surface(
        onClick = open,
        color = MaterialTheme.colorScheme.surfaceContainerLow,
        shape = shape,
        modifier = Modifier.fillMaxWidth().heightIn(min = 72.dp).semantics { spoken?.let { contentDescription = it } },
    ) {
        Row(Modifier.padding(horizontal = 20.dp, vertical = 12.dp), verticalAlignment = Alignment.CenterVertically) {
            PresenceDot(device.online)
            Spacer(Modifier.width(16.dp))
            Column {
                Text(device.name, style = MaterialTheme.typography.titleMedium)
                addresses?.let { Text(it) }
                Text(state, color = muted)
                also?.let { Text(it) }
                subnets?.let { Text(it, color = muted) }
            }
        }
    }
}

/** An address of a peer, with its label over it, its state under it and Copy. */
@Composable
private fun AddressRow(entry: AddressEntry, shape: RoundedCornerShape) {
    val muted = MaterialTheme.colorScheme.onSurfaceVariant
    Surface(color = MaterialTheme.colorScheme.surfaceContainerLow, shape = shape, modifier = Modifier.fillMaxWidth()) {
        Row(
            Modifier.padding(start = 20.dp, end = 8.dp).heightIn(min = if (entry.state == null) 72.dp else 88.dp).padding(vertical = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Column(Modifier.weight(1f).semantics(mergeDescendants = true) {}) {
                Text(entry.label, style = MaterialTheme.typography.labelMedium, color = muted)
                Text(entry.address, style = AddressStyle)
                entry.state?.let { Text(it, color = muted) }
            }
            CopyButton(entry.address, entry.copyLabel)
        }
    }
}

/** The names that lead to a peer, each with Copy, or why none does on this phone. */
@Composable
private fun PeerNamesPart(names: DeviceNames, openNetworkSettings: () -> Unit) {
    if (names == DeviceNames.None) return
    Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
        SectionTitle(Strings.PEER_NAMES)
        when (names) {
            DeviceNames.None -> Unit
            DeviceNames.Unsupported -> {
                SettingRow(Strings.PEER_NAMES_OFF_TITLE, Strings.PEER_NAMES_OFF_BODY, groupShape(0, 2), Modifier.semantics(mergeDescendants = true) {})
                ActionRow(Strings.OPEN_NETWORK_SETTINGS, openNetworkSettings, external = true)
            }
            is DeviceNames.Shown -> {
                Text(names.intro, Modifier.padding(start = 8.dp, end = 8.dp, bottom = 6.dp), color = MaterialTheme.colorScheme.onSurfaceVariant)
                names.rows.forEachIndexed { index, row -> NameRow(row, groupShape(index, names.rows.size)) }
            }
        }
    }
}

@Composable
private fun NameRow(row: PeerNameRow, shape: RoundedCornerShape) {
    Surface(color = MaterialTheme.colorScheme.surfaceContainerLow, shape = shape, modifier = Modifier.fillMaxWidth()) {
        Row(
            Modifier.padding(start = 20.dp, end = 8.dp).heightIn(min = 64.dp).padding(vertical = 8.dp),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Column(Modifier.weight(1f).semantics(mergeDescendants = true) {}) {
                Text(row.name, style = MaterialTheme.typography.titleMedium)
                Text(row.note, color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
            CopyButton(row.name, Strings.copyThis(row.name))
        }
    }
}

/**
 * A peer: its addresses with Copy, the path its traffic takes, its names, and its services on the
 * selected hub, each with Copy or Check again.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun PeerDetailScreen(
    peer: PeerPage,
    services: Loaded<ServiceList>,
    back: () -> Unit,
    checkAgain: () -> Unit,
    openNetworkSettings: () -> Unit = {},
) {
    Scaffold(topBar = { TopAppBar(title = {}, navigationIcon = { IconButton(back) { Icon(GroupnIcons.Back, Strings.BACK_TO_PEERS) } }) }) { padding ->
        Column(Modifier.fillMaxSize().padding(padding).verticalScroll(rememberScrollState()).padding(horizontal = 16.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Column(Modifier.padding(horizontal = 8.dp)) {
                Text(peer.name, Modifier.semantics { heading() }, style = MaterialTheme.typography.displaySmall, fontWeight = FontWeight.SemiBold)
                Row(verticalAlignment = Alignment.CenterVertically) {
                    PresenceDot(peer.online, size = 10)
                    Spacer(Modifier.width(8.dp))
                    Text(peer.line, color = MaterialTheme.colorScheme.onSurfaceVariant)
                }
            }
            Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                if (peer.entries.any { it.state != null }) SectionTitle(Strings.ADDRESSES)
                val rows = peer.entries.size + if (peer.path == null) 0 else 1
                peer.entries.forEachIndexed { index, entry -> AddressRow(entry, groupShape(index, rows)) }
                peer.path?.let {
                    Surface(color = MaterialTheme.colorScheme.surfaceContainerLow, shape = groupShape(rows - 1, rows), modifier = Modifier.fillMaxWidth()) {
                        Column(
                            Modifier.semantics(mergeDescendants = true) {}.heightIn(min = 72.dp).padding(horizontal = 20.dp, vertical = 8.dp),
                            verticalArrangement = Arrangement.Center,
                        ) {
                            Text(Strings.PATH, style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                            Text(it, style = MaterialTheme.typography.bodyLarge)
                        }
                    }
                }
            }
            PeerNamesPart(peer.names, openNetworkSettings)
            PeerServices(peer, services, checkAgain)
        }
    }
}

/** The peer's services on the selected hub, or why there are none here. */
@Composable
private fun PeerServices(peer: PeerPage, services: Loaded<ServiceList>, checkAgain: () -> Unit) {
    val place = peer.onSelected
    val own = (services as? Loaded.Ready)?.value?.let { list -> place?.let { NetworkModel.servicesOf(list, it.name) } }.orEmpty()
    val hub = peer.servicesHub
    Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
        SectionTitle(if (hub != null && own.isNotEmpty()) Strings.servicesOf(hub) else Strings.TAB_SERVICES)
        when {
            place == null -> peer.note?.let { ServicesNote(it) }
            services is Loaded.Loading -> Placeholder(Strings.LOADING)
            services is Loaded.Failed -> Placeholder(services.message, Strings.TRY_AGAIN, checkAgain)
            own.isEmpty() && hub != null -> ServicesNote(Strings.peerAnnouncesNoneOn(peer.name, hub))
            own.isEmpty() -> Placeholder(Strings.peerAnnouncesNone(peer.name))
            else -> Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                own.forEachIndexed { index, service ->
                    val endpoint = "${place.address}:${service.port}"
                    Surface(color = MaterialTheme.colorScheme.surfaceContainerLow, shape = groupShape(index, own.size), modifier = Modifier.fillMaxWidth()) {
                        Row(Modifier.padding(start = 20.dp, end = 8.dp).heightIn(min = 72.dp), verticalAlignment = Alignment.CenterVertically) {
                            Column(Modifier.weight(1f)) {
                                Text(service.name, style = MaterialTheme.typography.titleMedium)
                                ReachLine(service)
                            }
                            if (service.reach == ServiceReach.UNREACHABLE) {
                                OutlinedButton(checkAgain) { Text(Strings.CHECK_AGAIN) }
                            } else {
                                CopyButton(endpoint, Strings.copyThis(endpoint), tonal = false)
                            }
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun ServicesNote(text: String) {
    Text(text, Modifier.padding(horizontal = 8.dp), color = MaterialTheme.colorScheme.onSurfaceVariant)
}

@Composable
private fun ReachLine(service: ServiceRecord) {
    val tunnel = LocalTunnelColors.current
    val port = "${protocolName(service.protocol)} ${service.port}"
    when (service.reach) {
        ServiceReach.REACHABLE -> FlowRow {
            Text("$port · ", color = MaterialTheme.colorScheme.onSurfaceVariant)
            Row(verticalAlignment = Alignment.CenterVertically) {
                Icon(GroupnIcons.Check, null, Modifier.size(14.dp), tint = tunnel.tunnel)
                Text(" ${Strings.REACHABLE}", color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
        }
        ServiceReach.UNREACHABLE -> Row(verticalAlignment = Alignment.CenterVertically) {
            Icon(GroupnIcons.Close, null, Modifier.size(14.dp), tint = tunnel.down)
            Text(" $port · ${Strings.NOT_REACHABLE}", color = tunnel.down)
        }
        ServiceReach.CHECKING -> Text("$port · ${Strings.CHECKING}", color = MaterialTheme.colorScheme.onSurfaceVariant)
        ServiceReach.NOT_CHECKED -> Text(port, color = MaterialTheme.colorScheme.onSurfaceVariant)
    }
}

fun protocolName(protocol: ServiceProtocol) = when (protocol) {
    ServiceProtocol.TCP -> "TCP"
    ServiceProtocol.UDP -> "UDP"
}

/**
 * The Services tab: each peer's services with this phone's access level, then this phone's own.
 * `hub` is the selected hub's name where there are several; `instead` stands in place of the peers'
 * services where they can't be read.
 */
@Composable
fun ServicesTab(
    services: Loaded<ServiceList>,
    peers: List<PeerRecord>,
    local: List<LocalServiceRecord>,
    hub: String?,
    changeHub: () -> Unit,
    setLevel: (ServiceRecord, Level?) -> Unit,
    setHubOnly: (ServiceRecord, Boolean) -> Unit,
    addService: () -> Unit,
    removeLocal: (LocalServiceRecord) -> Unit,
    announce: (LocalServiceRecord, Boolean) -> Unit,
    retry: () -> Unit,
    instead: (@Composable () -> Unit)? = null,
) {
    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(horizontal = 16.dp)) {
        if (instead == null) {
            PeersServices(services, peers, hub, changeHub, setLevel, setHubOnly, retry)
        } else {
            instead()
        }
        SectionTitle(Strings.THIS_PHONE, Modifier.padding(top = 8.dp))
        if (local.isEmpty()) {
            Surface(color = MaterialTheme.colorScheme.surfaceContainerLow, shape = RoundedCornerShape(24.dp), modifier = Modifier.fillMaxWidth()) {
                Row(Modifier.padding(start = 20.dp, end = 8.dp).heightIn(min = 72.dp), verticalAlignment = Alignment.CenterVertically) {
                    Text(Strings.NO_LOCAL_SERVICES, Modifier.weight(1f), color = MaterialTheme.colorScheme.onSurfaceVariant)
                    FilledTonalButton(addService) { Text(Strings.ADD_A_SERVICE) }
                }
            }
        } else {
            Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                local.forEachIndexed { index, service ->
                    Surface(color = MaterialTheme.colorScheme.surfaceContainerLow, shape = groupShape(index, local.size), modifier = Modifier.fillMaxWidth()) {
                        Row(Modifier.padding(start = 20.dp, end = 4.dp).heightIn(min = 72.dp), verticalAlignment = Alignment.CenterVertically) {
                            Column(Modifier.weight(1f)) {
                                Text(service.name, style = MaterialTheme.typography.titleMedium)
                                Text("${protocolName(service.protocol)} ${service.port} · ${levelName(service.level, null)}", color = MaterialTheme.colorScheme.onSurfaceVariant)
                            }
                            Switch(service.announced, { announce(service, it) }, Modifier.semantics { contentDescription = Strings.announce(service.name) })
                            IconButton({ removeLocal(service) }) { Icon(GroupnIcons.Delete, Strings.remove(service.name)) }
                        }
                    }
                }
            }
            TextButton(addService, Modifier.padding(top = 4.dp)) { Text(Strings.ADD_A_SERVICE) }
        }
        Spacer(Modifier.height(24.dp))
    }
}

/** The peers' services on the selected hub, peer by peer. */
@Composable
private fun PeersServices(
    services: Loaded<ServiceList>,
    peers: List<PeerRecord>,
    hub: String?,
    changeHub: () -> Unit,
    setLevel: (ServiceRecord, Level?) -> Unit,
    setHubOnly: (ServiceRecord, Boolean) -> Unit,
    retry: () -> Unit,
) {
    hub?.let {
        val count = (services as? Loaded.Ready)?.value?.services?.size
        HubLine(if (count == null) Strings.servicesOf(it) else Strings.servicesOn(count, it), Strings.CHANGE_HUB, changeHub)
    }
    when (services) {
        Loaded.Loading -> Placeholder(Strings.LOADING)
        is Loaded.Failed -> Placeholder(services.message, Strings.TRY_AGAIN, retry)
        is Loaded.Ready -> {
            services.value.asOf?.let { Text(Strings.savedListAsOf(it), Modifier.padding(8.dp), color = MaterialTheme.colorScheme.onSurfaceVariant) }
            val groups = NetworkModel.byPeer(services.value)
            if (groups.isEmpty()) Placeholder(Strings.NO_SERVICES)
            groups.forEach { (peer, list) ->
                val address = NetworkModel.addressOf(peers, peer)
                SectionTitle(if (address != null) "$peer · $address" else peer)
                Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                    list.forEachIndexed { index, service ->
                        ServiceRow(service, address, hub, groupShape(index, list.size), setLevel, setHubOnly)
                    }
                }
            }
        }
    }
}

@Composable
private fun ServiceRow(
    service: ServiceRecord,
    address: String?,
    hub: String?,
    shape: RoundedCornerShape,
    setLevel: (ServiceRecord, Level?) -> Unit,
    setHubOnly: (ServiceRecord, Boolean) -> Unit,
) {
    var menu by remember { mutableStateOf(false) }
    Surface(color = if (menu) MaterialTheme.colorScheme.surfaceContainerHigh else MaterialTheme.colorScheme.surfaceContainerLow, shape = shape, modifier = Modifier.fillMaxWidth()) {
        val isStacked = LocalDensity.current.fontScale >= STACK_FROM_FONT_SCALE
        val copy = @Composable { address?.let { CopyButton("$it:${service.port}", Strings.copyThis("$it:${service.port}")) } }
        Row(Modifier.padding(start = 20.dp, end = 4.dp).heightIn(min = 92.dp).padding(vertical = 8.dp), verticalAlignment = Alignment.CenterVertically) {
            Column(Modifier.weight(1f)) {
                Text(service.name, style = MaterialTheme.typography.titleMedium)
                ReachLine(service)
                Text(accessLine(service, hub), style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                if (isStacked) copy()
            }
            if (!isStacked) copy()
            Box {
                IconButton({ menu = true }) { Icon(GroupnIcons.More, Strings.accessFor(service.name)) }
                DropdownMenu(menu, { menu = false }) {
                    Text(Strings.ACCESS_ON_THIS_PHONE, Modifier.padding(horizontal = 16.dp, vertical = 8.dp), style = MaterialTheme.typography.labelMedium)
                    LevelItem(Strings.peersChoice(service.peer, levelName(service.announced, null)), service.local == null) { menu = false; setLevel(service, null) }
                    listOf(Level.LAN, Level.INTERNET, Level.FULL).forEach { level ->
                        LevelItem(levelName(level, null), service.local == level) { menu = false; setLevel(service, level) }
                    }
                    hub?.let {
                        val isHubOnly = service.localForHub
                        HorizontalDivider(Modifier.padding(vertical = 8.dp))
                        DropdownMenuItem(
                            text = { Text(Strings.onlyWhileSelected(it)) },
                            onClick = { menu = false; setHubOnly(service, !isHubOnly) },
                            leadingIcon = { if (isHubOnly) Icon(GroupnIcons.Check, null, Modifier.size(18.dp)) else Spacer(Modifier.size(18.dp)) },
                            enabled = service.local != null,
                            modifier = Modifier.semantics {
                                role = Role.Checkbox
                                toggleableState = ToggleableState(isHubOnly)
                            },
                        )
                    }
                }
            }
        }
    }
}

/** "Access: always, only with home · set by you"; `hub` is null with one hub, where it goes unsaid. */
fun accessLine(service: ServiceRecord, hub: String?): String {
    val level = NetworkModel.effective(service)
    val text = when {
        hub == null || !service.localForHub -> levelName(level, null)
        level == Level.FULL -> Strings.onlyWith(Strings.LEVEL_FULL_SHORT, hub)
        else -> Strings.onlyWith(levelName(level, null), hub)
    }
    return Strings.access(text, service.local != null)
}

@Composable
private fun LevelItem(text: String, selected: Boolean, pick: () -> Unit) {
    DropdownMenuItem(
        text = { Text(text) },
        onClick = pick,
        leadingIcon = { if (selected) Icon(GroupnIcons.Check, null, Modifier.size(18.dp)) else Spacer(Modifier.size(18.dp)) },
        modifier = Modifier.semantics { this.selected = selected },
    )
}

/** A level as the canvas words it; `their` for the add form's "their profile". */
fun levelName(level: Level, their: Boolean?): String = when (level) {
    Level.LAN -> if (their == true) Strings.LEVEL_LAN_THEIR else Strings.LEVEL_LAN
    Level.INTERNET -> if (their == true) Strings.LEVEL_INTERNET_THEIR else Strings.LEVEL_INTERNET
    Level.FULL -> if (their == true) Strings.LEVEL_FULL_THEIR else Strings.LEVEL_FULL
}

/** Add a service on this phone: name, protocol, port, the level peers start from, announced. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun AddServiceScreen(save: (LocalServiceRecord, (String?) -> Unit) -> Unit, close: () -> Unit) {
    var name by remember { mutableStateOf("") }
    var protocol by remember { mutableStateOf(ServiceProtocol.TCP) }
    var port by remember { mutableStateOf("") }
    var level by remember { mutableStateOf(Level.LAN) }
    var announced by remember { mutableStateOf(true) }
    var error by remember { mutableStateOf<String?>(null) }
    val add = {
        val number = port.toIntOrNull()
        if (name.isBlank()) {
            error = Strings.NAME_NEEDED
        } else if (number == null || number !in 1..65535) {
            error = Strings.PORT_RANGE
        } else {
            save(LocalServiceRecord(name.trim(), protocol, number.toUShort(), level, announced)) { refusal ->
                if (refusal == null) close() else error = refusal
            }
        }
    }
    Scaffold(
        topBar = {
            TopAppBar(
                title = { Text(Strings.ADD_A_SERVICE, Modifier.semantics { heading() }) },
                navigationIcon = { IconButton(close) { Icon(GroupnIcons.Close, Strings.CLOSE) } },
                actions = { Button(add, Modifier.padding(end = 12.dp)) { Text(Strings.ADD) } },
            )
        },
    ) { padding ->
        Column(Modifier.fillMaxSize().padding(padding).verticalScroll(rememberScrollState()).padding(horizontal = 24.dp, vertical = 8.dp), verticalArrangement = Arrangement.spacedBy(16.dp)) {
            OutlinedTextField(name, { name = it; error = null }, label = { Text(Strings.NAME) }, singleLine = true, modifier = Modifier.fillMaxWidth())
            Row(verticalAlignment = Alignment.Bottom, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                val protocols = listOf(ServiceProtocol.TCP, ServiceProtocol.UDP)
                SingleChoiceSegmentedButtonRow(Modifier.width(160.dp).heightIn(min = 56.dp).semantics { contentDescription = Strings.PROTOCOL }) {
                    protocols.forEachIndexed { index, choice ->
                        SegmentedButton(choice == protocol, { protocol = choice }, SegmentedButtonDefaults.itemShape(index, protocols.size), icon = {}) {
                            Text(protocolName(choice))
                        }
                    }
                }
                OutlinedTextField(
                    port,
                    { port = it.filter(Char::isDigit).take(5); error = null },
                    label = { Text(Strings.PORT) },
                    singleLine = true,
                    textStyle = AddressStyle,
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
                    modifier = Modifier.weight(1f),
                )
            }
            error?.let { Text(it, color = LocalTunnelColors.current.down) }
            Column(Modifier.selectableGroup()) {
                Text(Strings.ACCESS_FOR_PEERS, fontWeight = FontWeight.SemiBold)
                Text(Strings.EACH_PEER_CAN_CHANGE, color = MaterialTheme.colorScheme.onSurfaceVariant)
                listOf(Level.LAN, Level.INTERNET, Level.FULL).forEach { choice ->
                    Row(
                        Modifier.fillMaxWidth().heightIn(min = 48.dp).selectable(choice == level, role = Role.RadioButton) { level = choice },
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        RadioButton(choice == level, null)
                        Spacer(Modifier.width(16.dp))
                        Text(levelName(choice, their = true))
                    }
                }
            }
            Row(Modifier.fillMaxWidth().heightIn(min = 56.dp), verticalAlignment = Alignment.CenterVertically) {
                Text(Strings.ANNOUNCE_TO_PEERS, Modifier.weight(1f), style = MaterialTheme.typography.bodyLarge)
                Switch(announced, { announced = it }, Modifier.semantics { contentDescription = Strings.ANNOUNCE_TO_PEERS })
            }
        }
    }
}
