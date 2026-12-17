package tech.mehran.groupn.core

import android.content.Context
import android.util.Log
import java.io.File
import java.util.concurrent.CopyOnWriteArrayList
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import uniffi.mobile_core.BundlePreview
import uniffi.mobile_core.Core
import uniffi.mobile_core.Host
import uniffi.mobile_core.LogLevel
import uniffi.mobile_core.PhysicalNetwork
import uniffi.mobile_core.Selection
import uniffi.mobile_core.Status
import uniffi.mobile_core.StatusListener
import uniffi.mobile_core.TunRequest
import uniffi.mobile_core.previewBundle

/** What the VpnService does for the core: protect sockets and establish the interface. */
interface VpnHost {
    fun protect(fd: Int): Boolean

    fun establish(request: TunRequest): Int
}

/** The core as the screens use it; a fake stands in for it in unit tests. */
interface CoreGateway {
    /** The agent's status; null until the core has started. */
    val status: StateFlow<Status?>

    /** Reads a bundle without importing it; throws when the bytes are not a bundle. */
    fun preview(bundle: ByteArray): BundlePreview

    /** Imports a GrouPN phone's bundle and the selection the next connect uses. */
    fun import(bundle: ByteArray, selection: Selection)

    /** Changes the profile or the exit, in place while connected. */
    fun select(selection: Selection)
}

/**
 * The one core of the app's process, shared by the screens and the VpnService. Its calls block,
 * so callers run them off the main thread.
 */
object CoreRuntime : CoreGateway {
    private const val TAG = "GroupnCore"
    private const val STATE_FOLDER = "core"

    private val statusFlow = MutableStateFlow<Status?>(null)
    override val status: StateFlow<Status?> = statusFlow

    private val listeners = CopyOnWriteArrayList<(Status) -> Unit>()

    @Volatile
    private var vpn: VpnHost? = null

    @Volatile
    private var core: Core? = null

    private val host = object : Host {
        override fun protect(fd: Int): Boolean = vpn?.protect(fd) ?: false

        override fun openTun(request: TunRequest): Int = vpn?.establish(request) ?: -1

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

    override fun import(bundle: ByteArray, selection: Selection) =
        started().importBundle(bundle, selection)

    override fun select(selection: Selection) = started().select(selection)

    fun connect(selection: Selection?) = started().connect(selection)

    fun disconnect() = started().disconnect()

    fun setNetwork(network: PhysicalNetwork?) {
        core?.setNetwork(network)
    }
}
