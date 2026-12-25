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
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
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
import uniffi.mobile_core.Level
import uniffi.mobile_core.LocalServiceRecord
import uniffi.mobile_core.PeerKind
import uniffi.mobile_core.PeerRecord
import uniffi.mobile_core.ServiceList
import uniffi.mobile_core.ServiceProtocol
import uniffi.mobile_core.ServiceReach
import uniffi.mobile_core.ServiceRecord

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

/** The online dot: filled teal when online, a grey ring when not. */
@Composable
private fun PresenceDot(online: Boolean, size: Int = 12) {
    val tunnel = LocalTunnelColors.current
    val modifier = Modifier.size(size.dp)
    if (online) {
        Box(modifier.background(tunnel.tunnel, CircleShape))
    } else {
        Box(modifier.border(2.dp, tunnel.direct, CircleShape))
    }
}

/** Whose lists these are, on a phone with several hubs, and the way to another hub's. */
@Composable
private fun HubLine(text: String, changeHub: () -> Unit) {
    Row(Modifier.fillMaxWidth().padding(start = 8.dp), verticalAlignment = Alignment.CenterVertically) {
        Text(text, Modifier.weight(1f), color = MaterialTheme.colorScheme.onSurfaceVariant)
        TextButton(changeHub, Modifier.heightIn(min = 48.dp)) { Text(Strings.CHANGE_HUB) }
    }
}

/**
 * The Peers tab: search, then each peer with its address and state. `hub` is the selected hub's
 * name where there are several, and `address` this phone's there. `isLocal` says which are reached
 * over the local network now.
 */
@Composable
fun PeersTab(
    peers: Loaded<List<PeerRecord>>,
    hub: String?,
    address: String?,
    isLocal: (PeerRecord) -> Boolean,
    query: String,
    search: (String) -> Unit,
    changeHub: () -> Unit,
    open: (PeerRecord) -> Unit,
    retry: () -> Unit,
) {
    Column(Modifier.fillMaxSize().padding(horizontal = 16.dp)) {
        SearchField(query, Strings.peerSearchHint(address), Strings.SEARCH_PEERS, search)
        if (hub == null) {
            Spacer(Modifier.height(12.dp))
        } else {
            val count = (peers as? Loaded.Ready)?.value?.let { all -> Strings.peersOn(all.size, hub, all.count { it.online }) }
            HubLine(count ?: Strings.peersOf(hub), changeHub)
        }
        when (peers) {
            Loaded.Loading -> Placeholder(Strings.LOADING)
            is Loaded.Failed -> Placeholder(if (peers.offline) Strings.PEERS_OFFLINE else peers.message, Strings.TRY_AGAIN, retry)
            is Loaded.Ready -> {
                val shown = NetworkModel.visible(peers.value, query)
                if (shown.isEmpty()) {
                    Placeholder(if (peers.value.isEmpty()) Strings.NO_PEERS else Strings.NO_MATCH)
                } else {
                    LazyColumn(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                        itemsIndexed(shown, key = { _, peer -> peer.address }) { index, peer ->
                            PeerRow(peer, isLocal(peer), groupShape(index, shown.size)) { open(peer) }
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun PeerRow(peer: PeerRecord, local: Boolean, shape: RoundedCornerShape, open: () -> Unit) {
    Surface(onClick = open, color = MaterialTheme.colorScheme.surfaceContainerLow, shape = shape, modifier = Modifier.fillMaxWidth().heightIn(min = 72.dp)) {
        Row(Modifier.padding(horizontal = 20.dp, vertical = 12.dp), verticalAlignment = Alignment.CenterVertically) {
            PresenceDot(peer.online)
            Spacer(Modifier.width(16.dp))
            Column {
                Text(peer.name, style = MaterialTheme.typography.titleMedium)
                Text(Strings.peerLine(peer.address, presence(peer), kindName(peer.kind), local), color = MaterialTheme.colorScheme.onSurfaceVariant)
                if (peer.subnets.isNotEmpty()) {
                    Text(Strings.publishes(peer.subnets), color = MaterialTheme.colorScheme.onSurfaceVariant)
                }
            }
        }
    }
}

private fun kindName(kind: PeerKind) = when (kind) {
    PeerKind.COMPUTER -> Strings.COMPUTER
    PeerKind.PHONE -> Strings.PHONE
}

private fun presence(peer: PeerRecord): String = when {
    peer.online -> Strings.ONLINE
    else -> peer.lastSeen?.let { Strings.seenAgo(it, System.currentTimeMillis() / 1000) } ?: Strings.OFFLINE_PEER
}

/**
 * A peer: its address with Copy, the `path` its traffic takes, and its services, each with Copy or
 * Check again.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun PeerDetailScreen(peer: PeerRecord, path: String?, services: Loaded<ServiceList>, back: () -> Unit, checkAgain: () -> Unit) {
    Scaffold(topBar = { TopAppBar(title = {}, navigationIcon = { IconButton(back) { Icon(GroupnIcons.Back, Strings.BACK_TO_PEERS) } }) }) { padding ->
        Column(Modifier.fillMaxSize().padding(padding).verticalScroll(rememberScrollState()).padding(horizontal = 16.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Column(Modifier.padding(horizontal = 8.dp)) {
                Text(peer.name, Modifier.semantics { heading() }, style = MaterialTheme.typography.displaySmall, fontWeight = FontWeight.SemiBold)
                Row(verticalAlignment = Alignment.CenterVertically) {
                    PresenceDot(peer.online, size = 10)
                    Spacer(Modifier.width(8.dp))
                    Text("${presence(peer)} · ${kindName(peer.kind)}", color = MaterialTheme.colorScheme.onSurfaceVariant)
                }
            }
            Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                val rows = if (path == null) 1 else 2
                Surface(color = MaterialTheme.colorScheme.surfaceContainerLow, shape = groupShape(0, rows), modifier = Modifier.fillMaxWidth()) {
                    Row(Modifier.padding(start = 20.dp, end = 8.dp).heightIn(min = 72.dp), verticalAlignment = Alignment.CenterVertically) {
                        Column(Modifier.weight(1f)) {
                            Text(Strings.ADDRESS, style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                            Text(peer.address, style = AddressStyle)
                        }
                        CopyButton(peer.address, Strings.copyThis(peer.address))
                    }
                }
                path?.let {
                    Surface(color = MaterialTheme.colorScheme.surfaceContainerLow, shape = groupShape(1, rows), modifier = Modifier.fillMaxWidth()) {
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
            SectionTitle(Strings.TAB_SERVICES)
            when (services) {
                Loaded.Loading -> Placeholder(Strings.LOADING)
                is Loaded.Failed -> Placeholder(services.message, Strings.TRY_AGAIN, checkAgain)
                is Loaded.Ready -> {
                    val own = NetworkModel.servicesOf(services.value, peer.name)
                    if (own.isEmpty()) Placeholder(Strings.peerAnnouncesNone(peer.name))
                    Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                        own.forEachIndexed { index, service ->
                            Surface(color = MaterialTheme.colorScheme.surfaceContainerLow, shape = groupShape(index, own.size), modifier = Modifier.fillMaxWidth()) {
                                Row(Modifier.padding(start = 20.dp, end = 8.dp).heightIn(min = 72.dp), verticalAlignment = Alignment.CenterVertically) {
                                    Column(Modifier.weight(1f)) {
                                        Text(service.name, style = MaterialTheme.typography.titleMedium)
                                        ReachLine(service)
                                    }
                                    if (service.reach == ServiceReach.UNREACHABLE) {
                                        OutlinedButton(checkAgain) { Text(Strings.CHECK_AGAIN) }
                                    } else {
                                        CopyButton("${peer.address}:${service.port}", Strings.copyThis("${peer.address}:${service.port}"), tonal = false)
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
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
 * `hub` is the selected hub's name where there are several.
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
) {
    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(horizontal = 16.dp)) {
        hub?.let {
            val count = (services as? Loaded.Ready)?.value?.services?.size
            HubLine(if (count == null) Strings.servicesOf(it) else Strings.servicesOn(count, it), changeHub)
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
