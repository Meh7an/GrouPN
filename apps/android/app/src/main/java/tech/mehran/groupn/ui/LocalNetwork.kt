package tech.mehran.groupn.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.selection.toggleable
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import tech.mehran.groupn.Strings
import tech.mehran.groupn.core.HubsGateway
import uniffi.mobile_core.DeviceAddressRecord
import uniffi.mobile_core.HubRecord
import uniffi.mobile_core.LanDirectOffer
import uniffi.mobile_core.Status

/** Whether Android lets the app use the local network, and what the user can do where it doesn't. */
enum class LocalNetworkAccess {
    ALLOWED,

    /** Android still shows its dialog. */
    ASK,

    /** Android no longer asks; only its settings change it. */
    SETTINGS,
}

/** A line under the switch: traffic goes on through the hub, so it is information, not a fault. */
data class LocalNetworkNote(val title: String, val body: String)

/** Which peers are reached over the local network, and why it is not used where it is on. */
object LocalNetwork {
    /** Whether a device is reached over the local network now, on a hub that has it online there. */
    fun isLocal(status: Status?, place: DeviceAddressRecord): Boolean =
        place.online == true && place.address in hub(status, place)?.directPeers.orEmpty()

    /** How the traffic to an address goes; null while its hub is not known. */
    fun path(status: Status?, place: DeviceAddressRecord): String? =
        if (isLocal(status, place)) Strings.PATH_LOCAL else hub(status, place)?.let { Strings.pathThrough(it.name) }

    /** What stops this phone, once, then each hub that does not take part. */
    fun notes(status: Status?, access: LocalNetworkAccess): List<LocalNetworkNote> {
        val hubs = Hubs.inOrder(status?.hubs.orEmpty())
        val device = when (access) {
            LocalNetworkAccess.ASK -> LocalNetworkNote(Strings.LOCAL_NETWORK_REFUSED, Strings.LOCAL_NETWORK_UNTIL_ALLOWED)
            LocalNetworkAccess.SETTINGS -> LocalNetworkNote(Strings.LOCAL_NETWORK_REFUSED, Strings.LOCAL_NETWORK_IN_SETTINGS)
            LocalNetworkAccess.ALLOWED ->
                hubs.firstNotNullOfOrNull { it.lanDirectProblem }?.let { LocalNetworkNote(Strings.LOCAL_NETWORK_BLOCKED, it) }
        }
        return listOfNotNull(device) + hubs.mapNotNull(::note)
    }

    private fun note(hub: HubRecord): LocalNetworkNote? = when (hub.lanDirect) {
        LanDirectOffer.TURNED_OFF -> LocalNetworkNote(Strings.hubLocalNetworkOff(hub.name), Strings.hubLocalNetworkOffBody(hub.name))
        LanDirectOffer.TOO_OLD -> LocalNetworkNote(Strings.hubTooOld(hub.name), Strings.hubTooOldBody(hub.name))
        LanDirectOffer.OFFERED, null -> null
    }

    private fun hub(status: Status?, place: DeviceAddressRecord): HubRecord? = status?.hubs?.firstOrNull { it.id == place.hub }
}

/** The switch while the core takes a change of it. */
class LocalNetworkModel(private val gateway: HubsGateway, private val background: Background) {
    private val pendingFlow = MutableStateFlow<Boolean?>(null)

    /** The position sent and not answered yet; null while none is on its way. */
    val pending: StateFlow<Boolean?> = pendingFlow

    private val errorFlow = MutableStateFlow<String?>(null)

    /** Why the last change failed; null after one that worked. */
    val error: StateFlow<String?> = errorFlow

    fun set(on: Boolean) {
        if (!pendingFlow.compareAndSet(null, on)) return
        errorFlow.value = null
        background {
            try {
                gateway.setLanDirect(on)
            } catch (error: Exception) {
                errorFlow.value = failure(error).message
            } finally {
                pendingFlow.value = null
            }
        }
    }
}

/** Settings' Local network: the switch, a row for each reason it is not used, and what to do. */
@Composable
fun LocalNetworkSection(
    on: Boolean,
    notes: List<LocalNetworkNote>,
    access: LocalNetworkAccess,
    error: String?,
    change: (Boolean) -> Unit,
    allow: () -> Unit,
    openAppSettings: () -> Unit,
) {
    val asks = on && access != LocalNetworkAccess.ALLOWED
    val count = 1 + notes.size + if (asks) 1 else 0
    Column {
        SectionTitle(Strings.LOCAL_NETWORK)
        Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
            Surface(color = MaterialTheme.colorScheme.surfaceContainerLow, shape = groupShape(0, count), modifier = Modifier.fillMaxWidth()) {
                Row(
                    Modifier.toggleable(on, role = Role.Switch, onValueChange = change).heightIn(min = 72.dp).padding(horizontal = 20.dp, vertical = 14.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Column(Modifier.weight(1f)) {
                        Text(Strings.USE_LOCAL_NETWORK, style = MaterialTheme.typography.bodyLarge)
                        Text(
                            if (on) "${Strings.USE_LOCAL_NETWORK_BODY} ${Strings.LOCAL_NETWORK_PAUSE}" else Strings.USE_LOCAL_NETWORK_BODY,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                    Spacer(Modifier.width(16.dp))
                    Switch(on, null)
                }
            }
            notes.forEachIndexed { index, note ->
                SettingRow(note.title, note.body, groupShape(index + 1, count), Modifier.semantics(mergeDescendants = true) {})
            }
            if (asks) {
                if (access == LocalNetworkAccess.ASK) {
                    ActionRow(Strings.ALLOW_LOCAL_NETWORK, allow)
                } else {
                    ActionRow(Strings.OPEN_ANDROID_SETTINGS, openAppSettings, external = true)
                }
            }
        }
        error?.let { Text(it, Modifier.padding(horizontal = 8.dp, vertical = 8.dp), color = MaterialTheme.colorScheme.error) }
    }
}
