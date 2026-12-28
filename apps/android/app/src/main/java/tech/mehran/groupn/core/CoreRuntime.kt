package tech.mehran.groupn.core

import android.content.Context
import android.content.Intent
import android.net.VpnService
import android.util.Log
import java.io.File
import java.util.concurrent.CopyOnWriteArrayList
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import tech.mehran.groupn.vpn.AppSettings
import tech.mehran.groupn.vpn.GroupnVpnService
import uniffi.mobile_core.BundlePreview
import uniffi.mobile_core.Core
import uniffi.mobile_core.DeviceListRecord
import uniffi.mobile_core.DiagnosticsReport
import uniffi.mobile_core.Host
import uniffi.mobile_core.HubImport
import uniffi.mobile_core.HubPreview
import uniffi.mobile_core.HubsLeftOn
import uniffi.mobile_core.Level
import uniffi.mobile_core.LocalServiceRecord
import uniffi.mobile_core.LogLevel
import uniffi.mobile_core.PeerNameList
import uniffi.mobile_core.PeerRecord
import uniffi.mobile_core.PhysicalNetwork
import uniffi.mobile_core.RuleList
import uniffi.mobile_core.RuleRecord
import uniffi.mobile_core.RulesImport
import uniffi.mobile_core.Selection
import uniffi.mobile_core.ServiceList
import uniffi.mobile_core.ServiceProtocol
import uniffi.mobile_core.Status
import uniffi.mobile_core.StatusListener
import uniffi.mobile_core.TunRequest
import uniffi.mobile_core.previewBundle

/** What the VpnService does for the core: protect sockets and establish the interface. */
interface VpnHost {
    fun protect(fd: Int): Boolean

    fun establish(request: TunRequest): Int

    /** The user turned a hub off, or removed or selected one, so there may be nothing left to run. */
    fun hubsChanged()
}

/**
 * The hubs as the screens use them, by the ids in [Status.hubs]. As [NetworkGateway], every call
 * blocks and fails with the core's `CoreException`s.
 */
interface HubsGateway {
    /** The hub a GrouPN phone's bundle is from; throws when the bytes are not such a bundle. */
    fun previewHub(bundle: ByteArray): HubPreview

    /**
     * Adds a bundle's hub, off, or replaces one already here. The selected hub, replaced while it
     * runs, connects again.
     */
    fun importHub(bundle: ByteArray, selection: Selection, name: String?): HubImport

    /** Turns a hub on, after Android's VPN consent. */
    fun connectHub(id: String)

    fun disconnectHub(id: String)

    /** Makes a hub the selected one; each stays on or off as it is. */
    fun selectHub(id: String)

    /** Returns the name the hub got, which a number follows when another has it. */
    fun renameHub(id: String, name: String): String

    /** Forgets a hub that is not the selected one. */
    fun removeHub(id: String)

    /** Lets this phone and its peers on one LAN reach each other without their hub, or not. */
    fun setLanDirect(on: Boolean)
}

/** The core as the screens use it; a fake stands in for it in unit tests. */
interface CoreGateway {
    /** The agent's status; null until the core has started. */
    val status: StateFlow<Status?>

    /** Reads a bundle without importing it; throws when the bytes are not a bundle. */
    fun preview(bundle: ByteArray): BundlePreview

    /** Changes the profile or the exit, in place while connected. */
    fun select(selection: Selection)
}

/**
 * The network, the services and the rules as the M4.3 screens use them. Every call blocks and
 * may reach the server, so callers run them on a background dispatcher; a fake stands in for it
 * in unit tests. Failures are the core's `CoreException`s.
 */
interface NetworkGateway {
    /** The selected hub's peers; throws while its LAN is not in use. */
    fun peers(): List<PeerRecord>

    /** The devices on every connected hub, each once; waits a few seconds at most for a slow hub. */
    fun devices(): DeviceListRecord

    /** The names this phone and its hubs' peers are reached by now; asks no hub. */
    fun peerNames(): PeerNameList

    fun services(): ServiceList

    /**
     * Sets or, with null, clears this phone's level for a peer's service: while the hub of id
     * `hub` is selected, or for every hub with null.
     */
    fun setServiceLevel(peer: String, protocol: ServiceProtocol, port: UShort, level: Level?, hub: String? = null)

    fun localServices(): List<LocalServiceRecord>

    fun setLocalServices(services: List<LocalServiceRecord>): List<LocalServiceRecord>

    fun freeAddresses(): List<UInt>

    /** Moves this phone to `10.66.0.<host>`; returns the new address. */
    fun requestAddress(host: UInt): String

    fun rules(): List<RuleRecord>

    /** Adds a rule; an *always* one goes through the hub of id `hub`, or the selected one for null. */
    fun addRule(list: RuleList, value: String, subdomains: Boolean, hub: String? = null)

    /** Makes `rule` the one the other arguments say, in its place when it stays in its list. */
    fun updateRule(rule: RuleRecord, list: RuleList, value: String, subdomains: Boolean, hub: String?)

    fun removeRule(rule: RuleRecord)

    fun setApps(list: RuleList, packages: List<String>)

    fun importRules(file: String): RulesImport

    fun rulesFile(): String

    fun diagnostics(client: String): DiagnosticsReport
}

/**
 * The one core of the app's process, shared by the screens and the VpnService. Its calls block,
 * so callers run them off the main thread.
 */
object CoreRuntime : CoreGateway, NetworkGateway, HubsGateway {
    private const val TAG = "GroupnCore"
    private const val STATE_FOLDER = "core"

    private val statusFlow = MutableStateFlow<Status?>(null)
    override val status: StateFlow<Status?> = statusFlow

    private val listeners = CopyOnWriteArrayList<(Status) -> Unit>()

    @Volatile
    private var vpn: VpnHost? = null

    @Volatile
    private var core: Core? = null

    @Volatile
    private var appContext: Context? = null

    /** How long an edit waits for the VPN service it started to attach. */
    private const val ATTACH_WAIT_MILLIS = 5_000L
    private const val ATTACH_POLL_MILLIS = 50L

    /** Keeps a service that ends from turning off the hubs the next one has just turned on. */
    private val holdLock = Any()

    private val host = object : Host {
        override fun protect(fd: Int): Boolean = vpn?.protect(fd) ?: false

        override fun openTun(request: TunRequest): Int = vpn?.establish(request) ?: -1

        /** Android takes the interface away once its descriptor is closed. */
        override fun closeTun() = Unit

        override fun log(level: LogLevel, target: String, message: String) {
            val priority = when (level) {
                LogLevel.ERROR -> Log.ERROR
                LogLevel.WARN -> Log.WARN
                LogLevel.INFO -> Log.INFO
                LogLevel.DEBUG -> Log.DEBUG
            }
            Log.println(priority, TAG, "$target: $message")
        }
    }

    private val statusListener = object : StatusListener {
        override fun onStatus(status: Status) {
            statusFlow.value = status
            listeners.forEach { it(status) }
        }
    }

    /** Starts the core once per process, off, with what it saved. Blocks. */
    fun start(context: Context): Core = synchronized(this) {
        appContext = context.applicationContext
        core ?: Core(stateFolder(context).path, host).also { started ->
            started.setStatusListener(statusListener)
            statusFlow.value = started.status()
            core = started
        }
    }

    private fun stateFolder(context: Context): File =
        File(context.filesDir, STATE_FOLDER).also { it.mkdirs() }

    private fun started(): Core = checkNotNull(core) { "the core has not started" }

    /** The VpnService while it runs; the core's sockets and interface go through it. */
    fun attach(host: VpnHost?) {
        vpn = host
    }

    fun addListener(listener: (Status) -> Unit) {
        listeners.add(listener)
    }

    fun removeListener(listener: (Status) -> Unit) {
        listeners.remove(listener)
    }

    override fun preview(bundle: ByteArray): BundlePreview = previewBundle(bundle)

    override fun select(selection: Selection) = started().select(selection)

    /** The status at this moment, which [status] may not have yet. */
    fun now(): Status? = core?.status()

    fun connect(selection: Selection?) = started().connect(selection)

    fun disconnect() = started().disconnect()

    /** Notes that the user left the selected hub on, before it can connect. */
    fun leaveOn() = started().leaveOn()

    /** Which hubs the user left on, whether or not they run now. */
    fun hubsLeftOn(): HubsLeftOn = started().hubsLeftOn()

    /** Turns the hubs off for now, and keeps which ones the user left on. */
    fun holdHubs(withSelected: Boolean) = synchronized(holdLock) { started().holdHubs(withSelected) }

    /** Turns on the hubs the user left on, but for the selected one, which [connect] does. */
    fun releaseHubs() = synchronized(holdLock) { started().releaseHubs() }

    /** Without the VPN service, no hub beside the selected one has an interface to run on. */
    fun holdDetached() {
        synchronized(holdLock) {
            if (vpn == null) runCatching { started().holdHubs(false) }
        }
    }

    override fun previewHub(bundle: ByteArray): HubPreview = started().previewHub(bundle)

    override fun importHub(bundle: ByteArray, selection: Selection, name: String?): HubImport {
        val imported = started().importHub(bundle, selection, name)
        if (imported.selected) {
            if (imported.wasOn && vpn != null) {
                startService { GroupnVpnService.connectIntent(it, null) }
            } else {
                setWanted(false)
            }
        }
        return imported
    }

    override fun connectHub(id: String) {
        if (isSelected(id)) {
            startService { GroupnVpnService.connectIntent(it, null) }
            return
        }
        started().connectHub(id)
        startService(GroupnVpnService::connectOthersIntent)
    }

    override fun disconnectHub(id: String) {
        if (isSelected(id)) setWanted(false)
        started().disconnectHub(id)
        vpn?.hubsChanged()
    }

    override fun selectHub(id: String) {
        started().selectHub(id)
        setWanted(started().hubsLeftOn().selected)
        vpn?.hubsChanged()
    }

    override fun renameHub(id: String, name: String): String = started().renameHub(id, name)

    override fun removeHub(id: String) {
        started().removeHub(id)
        vpn?.hubsChanged()
    }

    override fun setLanDirect(on: Boolean) = started().setLanDirect(on)

    private fun isSelected(id: String): Boolean = now()?.hubs.orEmpty().any { it.selected && it.id == id }

    private fun setWanted(wanted: Boolean) {
        appContext?.let { AppSettings.of(it).wanted = wanted }
    }

    private fun startService(intent: (Context) -> Intent) {
        val context = checkNotNull(appContext) { "the core has not started" }
        context.startForegroundService(intent(context))
    }

    fun setNetwork(network: PhysicalNetwork?) {
        core?.setNetwork(network)
    }

    fun setScreenOn(on: Boolean) {
        core?.setScreenOn(on)
    }

    /** Whether the VPN service is attached, so the core can open the interface and protect sockets. */
    val vpnAttached: Boolean get() = vpn != null

    /**
     * Starts the VPN service if it is not running, and waits for it to attach: always rules and
     * kept services need the narrow VPN even while off, so a change that may want the interface
     * runs with the service up. Blocks; never call it on the main thread. False when Android's VPN
     * consent is still missing, so nothing can be started.
     */
    fun ensureVpn(): Boolean {
        if (vpn != null) return true
        val context = appContext ?: return false
        if (VpnService.prepare(context) != null) return false
        context.startForegroundService(GroupnVpnService.keepIntent(context))
        val deadline = System.currentTimeMillis() + ATTACH_WAIT_MILLIS
        while (vpn == null && System.currentTimeMillis() < deadline) Thread.sleep(ATTACH_POLL_MILLIS)
        return vpn != null
    }

    override fun peers(): List<PeerRecord> = started().peers()

    override fun devices(): DeviceListRecord = started().devices()

    override fun peerNames(): PeerNameList = started().peerNames()

    override fun services(): ServiceList = started().services()

    override fun setServiceLevel(peer: String, protocol: ServiceProtocol, port: UShort, level: Level?, hub: String?) {
        ensureVpn()
        started().setServiceLevel(peer, protocol, port, level, hub)
    }

    override fun localServices(): List<LocalServiceRecord> = started().localServices()

    override fun setLocalServices(services: List<LocalServiceRecord>): List<LocalServiceRecord> =
        started().setLocalServices(services)

    override fun freeAddresses(): List<UInt> = started().freeAddresses()

    override fun requestAddress(host: UInt): String = started().requestAddress(host)

    override fun rules(): List<RuleRecord> = started().rules()

    override fun addRule(list: RuleList, value: String, subdomains: Boolean, hub: String?) {
        ensureVpn()
        started().addRule(list, value, subdomains, hub)
    }

    override fun updateRule(rule: RuleRecord, list: RuleList, value: String, subdomains: Boolean, hub: String?) {
        ensureVpn()
        started().updateRule(rule, list, value, subdomains, hub)
    }

    override fun removeRule(rule: RuleRecord) {
        ensureVpn()
        started().removeRule(rule)
    }

    override fun setApps(list: RuleList, packages: List<String>) {
        ensureVpn()
        started().setApps(list, packages)
    }

    override fun importRules(file: String): RulesImport {
        ensureVpn()
        return started().importRules(file)
    }

    override fun rulesFile(): String = started().rulesFile()

    override fun diagnostics(client: String): DiagnosticsReport = started().diagnostics(client)
}
