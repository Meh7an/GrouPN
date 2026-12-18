package tech.mehran.groupn.ui

import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import tech.mehran.groupn.Strings
import tech.mehran.groupn.core.NetworkGateway
import uniffi.mobile_core.CoreException
import uniffi.mobile_core.Level
import uniffi.mobile_core.LocalServiceRecord
import uniffi.mobile_core.PeerRecord
import uniffi.mobile_core.ServiceList
import uniffi.mobile_core.ServiceRecord

/** Runs a blocking call off the main thread: a coroutine on Android, at once in unit tests. */
typealias Background = (() -> Unit) -> Unit

/** Something read from the core that may need the server. */
sealed interface Loaded<out T> {
    data object Loading : Loaded<Nothing>

    data class Ready<T>(val value: T) : Loaded<T>

    /** `offline` when the phone is not on the overlay now, rather than a refusal or a fault. */
    data class Failed(val message: String, val offline: Boolean) : Loaded<Nothing>
}

/** What a failed call says to the user. */
fun failure(error: Exception): Loaded.Failed = when (error) {
    is CoreException.Offline -> Loaded.Failed(Strings.OFFLINE, offline = true)
    is CoreException.AddressTaken -> Loaded.Failed(Strings.addressTakenBy(error.by), offline = false)
    is CoreException.AdminOnly -> Loaded.Failed(Strings.ADMIN_ONLY_ADDRESS, offline = false)
    is CoreException.Invalid -> Loaded.Failed(error.reason, offline = false)
    is CoreException.Failed -> Loaded.Failed(error.reason, offline = false)
    else -> Loaded.Failed(error.message.orEmpty(), offline = false)
}

/** The Peers and Services tabs and this phone's own services (the canvas's Peers board). */
class NetworkModel(private val gateway: NetworkGateway, private val background: Background) {
    private val peersFlow = MutableStateFlow<Loaded<List<PeerRecord>>>(Loaded.Loading)
    val peers: StateFlow<Loaded<List<PeerRecord>>> = peersFlow

    private val queryFlow = MutableStateFlow("")
    val query: StateFlow<String> = queryFlow

    private val servicesFlow = MutableStateFlow<Loaded<ServiceList>>(Loaded.Loading)
    val services: StateFlow<Loaded<ServiceList>> = servicesFlow

    private val localFlow = MutableStateFlow<List<LocalServiceRecord>>(emptyList())
    val local: StateFlow<List<LocalServiceRecord>> = localFlow

    private val messageFlow = MutableStateFlow<String?>(null)

    /** A change that failed, shown until dismissed. */
    val message: StateFlow<String?> = messageFlow

    fun refreshPeers() = background {
        peersFlow.value = try {
            Loaded.Ready(gateway.peers().sortedBy { it.name })
        } catch (error: Exception) {
            failure(error)
        }
    }

    /** Reads the services and this phone's own; "Check again" too, since the server probes them. */
    fun refreshServices() = background {
        servicesFlow.value = try {
            Loaded.Ready(gateway.services())
        } catch (error: Exception) {
            failure(error)
        }
        localFlow.value = runCatching { gateway.localServices() }.getOrDefault(localFlow.value)
    }

    fun search(text: String) {
        queryFlow.value = text
    }

    /** Sets or, with null, clears this phone's level for a peer's service, then reads the list again. */
    fun setLevel(service: ServiceRecord, level: Level?) = background {
        try {
            gateway.setServiceLevel(service.peer, service.protocol, service.port, level)
        } catch (error: Exception) {
            messageFlow.value = failure(error).message
            return@background
        }
        servicesFlow.value = try {
            Loaded.Ready(gateway.services())
        } catch (error: Exception) {
            failure(error)
        }
    }

    /** Adds a service on this phone, replacing one on the same protocol and port. */
    fun addLocal(service: LocalServiceRecord, done: (String?) -> Unit) {
        val others = localFlow.value.filterNot { it.protocol == service.protocol && it.port == service.port }
        saveLocal(others + service, done)
    }

    fun removeLocal(service: LocalServiceRecord) = saveLocal(localFlow.value - service) {}

    fun setAnnounced(service: LocalServiceRecord, announced: Boolean) =
        saveLocal(localFlow.value.map { if (it == service) it.copy(announced = announced) else it }) {}

    fun dismissMessage() {
        messageFlow.value = null
    }

    private fun saveLocal(services: List<LocalServiceRecord>, done: (String?) -> Unit) = background {
        try {
            localFlow.value = gateway.setLocalServices(services)
            done(null)
        } catch (error: Exception) {
            done(failure(error).message)
        }
    }

    companion object {
        /** The peers whose name or address holds `query`, ignoring case. */
        fun visible(peers: List<PeerRecord>, query: String): List<PeerRecord> {
            val text = query.trim()
            if (text.isEmpty()) return peers
            return peers.filter { it.name.contains(text, ignoreCase = true) || it.address.contains(text) }
        }

        /** `peer`'s services, by name. */
        fun servicesOf(list: ServiceList, peer: String): List<ServiceRecord> =
            list.services.filter { it.peer == peer }.sortedBy { it.name }

        /** The services grouped by peer, peers by name. */
        fun byPeer(list: ServiceList): List<Pair<String, List<ServiceRecord>>> =
            list.services.groupBy { it.peer }.toSortedMap().map { (peer, services) -> peer to services.sortedBy { it.name } }

        /** The level that applies: this phone's own, else the peer's. */
        fun effective(service: ServiceRecord): Level = service.local ?: service.announced
    }
}

/** The Change my address sheet: a host number typed or picked from the free ones. */
class AddressChange(
    private val gateway: NetworkGateway,
    private val background: Background,
    /** This phone's address now, such as 10.66.0.21. */
    val current: String,
) {
    /** "10.66.0.", shown before the field. */
    val prefix: String = current.substringBeforeLast('.') + "."
    private val currentHost = current.substringAfterLast('.').toUIntOrNull()

    private val freeFlow = MutableStateFlow<List<UInt>>(emptyList())
    val free: StateFlow<List<UInt>> = freeFlow

    private val inputFlow = MutableStateFlow("")
    val input: StateFlow<String> = inputFlow

    private val errorFlow = MutableStateFlow<String?>(null)
    val error: StateFlow<String?> = errorFlow

    private val busyFlow = MutableStateFlow(false)
    val busy: StateFlow<Boolean> = busyFlow

    private val movedFlow = MutableStateFlow<String?>(null)

    /** The new address once the move is done. */
    val moved: StateFlow<String?> = movedFlow

    fun load() = background {
        try {
            freeFlow.value = gateway.freeAddresses().take(MAX_SUGGESTIONS)
        } catch (error: Exception) {
            errorFlow.value = failure(error).message
        }
    }

    fun type(text: String) {
        inputFlow.value = text.filter(Char::isDigit).take(3)
        errorFlow.value = null
    }

    fun submit() {
        val host = inputFlow.value.toUIntOrNull()
        if (host == null || host < FIRST_HOST || host > LAST_HOST) {
            errorFlow.value = Strings.HOST_RANGE
            return
        }
        if (host == currentHost) {
            errorFlow.value = Strings.addressIsYours(current)
            return
        }
        busyFlow.value = true
        background {
            try {
                movedFlow.value = gateway.requestAddress(host)
            } catch (error: Exception) {
                errorFlow.value = when (error) {
                    is CoreException.AddressTaken -> Strings.addressTaken(error.by, prefix + host)
                    else -> failure(error).message
                }
            } finally {
                busyFlow.value = false
            }
        }
    }

    companion object {
        const val FIRST_HOST = 2u
        const val LAST_HOST = 254u
        const val MAX_SUGGESTIONS = 6
    }
}
