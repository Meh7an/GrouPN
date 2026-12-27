package tech.mehran.groupn.ui

import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicInteger
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.update
import tech.mehran.groupn.Strings
import tech.mehran.groupn.core.NetworkGateway
import uniffi.mobile_core.CoreException
import uniffi.mobile_core.DeviceListRecord
import uniffi.mobile_core.HubRecord
import uniffi.mobile_core.Level
import uniffi.mobile_core.LocalServiceRecord
import uniffi.mobile_core.PeerNameList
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

    /** The selected hub's peers, whose addresses the services need. */
    val peers: StateFlow<Loaded<List<PeerRecord>>> = peersFlow

    private val devicesFlow = MutableStateFlow<Loaded<DeviceListRecord>>(Loaded.Loading)

    /** The Peers tab: the devices of every connected hub, or of the selected one while it is alone. */
    val devices: StateFlow<Loaded<DeviceListRecord>> = devicesFlow

    /** How many reads of [devices] were asked for. */
    private val devicesRead = AtomicInteger()

    private val namesFlow = MutableStateFlow<PeerNameList?>(null)

    /** The names the devices are reached by; null until they were read. */
    val names: StateFlow<PeerNameList?> = namesFlow

    private val queryFlow = MutableStateFlow("")
    val query: StateFlow<String> = queryFlow

    private val servicesFlow = MutableStateFlow<Loaded<ServiceList>>(Loaded.Loading)
    val services: StateFlow<Loaded<ServiceList>> = servicesFlow

    private val localFlow = MutableStateFlow<List<LocalServiceRecord>>(emptyList())
    val local: StateFlow<List<LocalServiceRecord>> = localFlow

    private val messageFlow = MutableStateFlow<String?>(null)

    /** A change that failed, shown until dismissed. */
    val message: StateFlow<String?> = messageFlow

    /** The hubs as the last status has them. */
    @Volatile
    private var hubs: List<HubRecord> = emptyList()

    /** The selected hub, whose services the list is; null until the first is known. */
    private val hub: String? get() = hubs.firstOrNull { it.selected }?.id

    /** Whether a change of level is on its way; one goes at a time, as each may take two calls. */
    private val levelBusy = AtomicBoolean(false)

    /**
     * Takes the status's hubs. Another hub's lists go when the selected hub changes, before the new
     * ones are read; the peers of several hubs stay, since the hubs do.
     */
    fun showHubs(now: List<HubRecord>) {
        val before = hub
        hubs = now
        if (before == null || hub == before) return
        peersFlow.value = Loaded.Loading
        servicesFlow.value = Loaded.Loading
        if (!Hubs.isAnotherOn(now)) devicesFlow.value = Loaded.Loading
    }

    fun refreshPeers() = background { read(peersFlow, ::sortedPeers) }

    /**
     * Reads the Peers tab's list, then the names, which the core learns with it. An answer from
     * before a hub came, left or stopped is dropped, and so is one that a later read overtook.
     */
    fun refreshDevices() {
        val read = devicesRead.incrementAndGet()
        background {
            val asked = hubs
            val answer = load {
                if (Hubs.isAnotherOn(asked)) gateway.devices() else Devices.of(sortedPeers(), asked.firstOrNull { it.selected })
            }
            if (read == devicesRead.get() && Hubs.standing(asked) == Hubs.standing(hubs)) devicesFlow.value = answer
            readNames()
        }
    }

    fun refreshNames() = background(::readNames)

    /** One read at a time, so that the last one shown is the last one made. A failed one keeps the names. */
    @Synchronized
    private fun readNames() {
        runCatching { gateway.peerNames() }.onSuccess { namesFlow.value = it }
    }

    /** Before the lists are read again because they can be now: a failure from before says nothing. */
    fun forgetFailures() {
        forgetFailure(peersFlow)
        forgetFailure(devicesFlow)
        forgetFailure(servicesFlow)
    }

    private fun <T> forgetFailure(flow: MutableStateFlow<Loaded<T>>) = flow.update { if (it is Loaded.Failed) Loaded.Loading else it }

    private fun sortedPeers() = gateway.peers().sortedWith(compareBy(PeerRecord::name, PeerRecord::address))

    /** Reads the peers' services; "Check again" too, since the server probes them. */
    fun refreshServices() = background { read(servicesFlow, gateway::services) }

    /** Reads this phone's own services, which need no hub. */
    fun refreshLocalServices() = background {
        localFlow.value = runCatching { gateway.localServices() }.getOrDefault(localFlow.value)
    }

    /** Shows what `call` reads, unless another hub was selected meanwhile. */
    private fun <T> read(into: MutableStateFlow<Loaded<T>>, call: () -> T) {
        val asked = hub
        val answer = load(call)
        if (asked == hub) into.value = answer
    }

    private fun <T> load(call: () -> T): Loaded<T> = try {
        Loaded.Ready(call())
    } catch (error: Exception) {
        failure(error)
    }

    fun search(text: String) {
        queryFlow.value = text
    }

    /**
     * Sets or, with null, clears this phone's level for a peer's service, for the selected hub
     * alone where the level is; then reads the list again.
     */
    fun setLevel(service: ServiceRecord, level: Level?) = changeLevel(
        when {
            !service.localForHub -> listOf(LevelChange(level, forHub = false))
            // Clearing only the hub's level would bring back one set for every hub.
            level == null -> listOf(LevelChange(null, forHub = true), LevelChange(null, forHub = false))
            else -> listOf(LevelChange(level, forHub = true))
        },
        service,
    )

    /**
     * Makes this phone's level for a service count only while the selected hub is selected, or for
     * every hub again. The new one is set before the old one is cleared, so that the service keeps
     * its level throughout.
     */
    fun setHubOnly(service: ServiceRecord, hubOnly: Boolean) {
        val level = service.local ?: return
        if (service.localForHub == hubOnly) return
        changeLevel(listOf(LevelChange(level, forHub = hubOnly), LevelChange(null, forHub = !hubOnly)), service)
    }

    private class LevelChange(val level: Level?, val forHub: Boolean)

    private fun changeLevel(changes: List<LevelChange>, service: ServiceRecord) {
        val selected = hub
        if (changes.any { it.forHub } && selected == null) return
        if (!levelBusy.compareAndSet(false, true)) return
        background {
            try {
                changes.forEach { change ->
                    gateway.setServiceLevel(service.peer, service.protocol, service.port, change.level, if (change.forHub) selected else null)
                }
            } catch (error: Exception) {
                messageFlow.value = failure(error).message
            } finally {
                levelBusy.set(false)
            }
            read(servicesFlow, gateway::services)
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
        /**
         * The address of the peer a service names; null when no peer or more than one has the
         * name, since services do not say which.
         */
        fun addressOf(peers: List<PeerRecord>, name: String): String? = peers.singleOrNull { it.name == name }?.address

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
