package tech.mehran.groupn.vpn

import android.app.PendingIntent
import android.content.Intent
import android.content.pm.ServiceInfo
import android.net.IpPrefix
import android.net.Network
import android.net.VpnService
import android.os.Build
import android.util.Log
import java.net.InetAddress
import java.util.concurrent.Executors
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import tech.mehran.groupn.MainActivity
import tech.mehran.groupn.core.CoreRuntime
import tech.mehran.groupn.core.VpnHost
import tech.mehran.groupn.ui.AlwaysOn
import tech.mehran.groupn.ui.HeroKind
import tech.mehran.groupn.ui.StatusText
import uniffi.mobile_core.Connection
import uniffi.mobile_core.ExitRoute
import uniffi.mobile_core.Profile
import uniffi.mobile_core.Selection
import uniffi.mobile_core.Status
import uniffi.mobile_core.TunRequest

/**
 * The VPN: a foreground service, so a killed process is not the end of it (M0.5), started by the
 * app, by its notification, or by Android's always-on at boot. The core does the work; this
 * class gives it Android's interface, `protect` and the physical network.
 */
class GroupnVpnService : VpnService(), VpnHost {
    private val worker = Executors.newSingleThreadExecutor()
    private lateinit var networks: PhysicalNetworks

    @Volatile
    private var underlying: Network? = null
    private var shown: HeroKind? = null

    private val listener: (Status) -> Unit = { status ->
        val kind = StatusText.of(status, Notifications::clockTime).kind
        Notifications.update(this, status)
        Notifications.alert(this, shown, kind)
        shown = kind
    }

    override fun onCreate() {
        super.onCreate()
        Notifications.createChannels(this)
        CoreRuntime.start(this)
        CoreRuntime.attach(this)
        CoreRuntime.addListener(listener)
        networks = PhysicalNetworks(this) { network, physical ->
            underlying = network
            setUnderlyingNetworks(network?.let { arrayOf(it) })
            runCatching { CoreRuntime.setNetwork(physical) }
                .onFailure { Log.w(TAG, "the core refused the network: ${it.message}") }
        }
        networks.start()
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        goForeground()
        alwaysOnFlow.value = AlwaysOn(isAlwaysOn, isLockdownEnabled)
        when (intent?.action) {
            ACTION_DISCONNECT -> worker.execute(::disconnect)
            else -> {
                val selection = intent?.selection()
                worker.execute { connect(selection) }
            }
        }
        return START_STICKY
    }

    override fun onRevoke() {
        worker.execute(::disconnect)
        super.onRevoke()
    }

    override fun onDestroy() {
        CoreRuntime.removeListener(listener)
        CoreRuntime.attach(null)
        networks.stop()
        worker.shutdown()
        super.onDestroy()
    }

    override fun establish(request: TunRequest): Int = try {
        val builder = Builder()
            .setSession(SESSION)
            .setMtu(request.mtu.toInt())
            .setConfigureIntent(
                PendingIntent.getActivity(
                    this,
                    0,
                    Intent(this, MainActivity::class.java),
                    PendingIntent.FLAG_IMMUTABLE,
                ),
            )
        request.addresses.forEach { text -> prefix(text).let { (address, length) -> builder.addAddress(address, length) } }
        request.routes.forEach { text -> prefix(text).let { (address, length) -> builder.addRoute(address, length) } }
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            request.excludedRoutes.forEach { text ->
                prefix(text).let { (address, length) ->
                    builder.excludeRoute(IpPrefix(InetAddress.getByName(address), length))
                }
            }
        }
        request.dnsServers.forEach { builder.addDnsServer(it) }
        underlying?.let { builder.setUnderlyingNetworks(arrayOf(it)) }
        builder.establish()?.detachFd() ?: -1
    } catch (error: Exception) {
        Log.e(TAG, "establish failed: ${error.message}")
        -1
    }

    private fun goForeground() {
        val notification = Notifications.running(this, CoreRuntime.status.value)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
            startForeground(Notifications.RUNNING_ID, notification, ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE)
        } else {
            startForeground(Notifications.RUNNING_ID, notification)
        }
    }

    /** Connects, after waiting for a network at boot, retrying as an always-on start needs. */
    private fun connect(selection: Selection?) {
        if (CoreRuntime.status.value?.selection == null) {
            Log.i(TAG, "no bundle imported; nothing to connect")
            finish()
            return
        }
        if (!networks.waitForResolvers(NETWORK_WAIT_MILLIS)) {
            Log.w(TAG, "no physical network after ${NETWORK_WAIT_MILLIS / 1000} s; trying anyway")
        }
        repeat(CONNECT_ATTEMPTS) { attempt ->
            try {
                CoreRuntime.connect(selection)
                return
            } catch (error: Exception) {
                Log.w(TAG, "connect attempt ${attempt + 1} failed: ${error.message}")
                Thread.sleep(RETRY_MILLIS)
            }
        }
        finish()
    }

    private fun disconnect() {
        runCatching { CoreRuntime.disconnect() }
            .onFailure { Log.w(TAG, "disconnect failed: ${it.message}") }
        val status = CoreRuntime.status.value
        val narrow = status != null && (status.alwaysRules > 0u || status.servicesKept > 0u)
        if (!narrow) finish()
    }

    /** Stops the service when nothing runs in the VPN. */
    private fun finish() {
        if (CoreRuntime.status.value?.connection !is Connection.Off) return
        stopForeground(STOP_FOREGROUND_REMOVE)
        stopSelf()
    }

    private fun prefix(text: String): Pair<String, Int> {
        val (address, length) = text.split('/')
        return address to length.toInt()
    }

    private fun Intent.selection(): Selection? {
        val profile = getStringExtra(EXTRA_PROFILE)?.let(Profile::valueOf) ?: return null
        val exit = getStringExtra(EXTRA_EXIT)?.let(ExitRoute::valueOf) ?: return null
        return Selection(profile, exit)
    }

    companion object {
        private const val TAG = "GroupnVpn"
        private const val SESSION = "GrouPN"
        const val ACTION_CONNECT = "tech.mehran.groupn.CONNECT"
        const val ACTION_DISCONNECT = "tech.mehran.groupn.DISCONNECT"
        const val EXTRA_PROFILE = "profile"
        const val EXTRA_EXIT = "exit"
        private const val NETWORK_WAIT_MILLIS = 30_000L
        private const val CONNECT_ATTEMPTS = 3
        private const val RETRY_MILLIS = 3_000L

        private val alwaysOnFlow = MutableStateFlow<AlwaysOn?>(null)

        /** Android's always-on and lockdown for GrouPN, as the service last read them. */
        val alwaysOn: StateFlow<AlwaysOn?> = alwaysOnFlow

        fun connectIntent(context: android.content.Context, selection: Selection?): Intent =
            Intent(context, GroupnVpnService::class.java).setAction(ACTION_CONNECT).apply {
                selection?.let {
                    putExtra(EXTRA_PROFILE, it.profile.name)
                    putExtra(EXTRA_EXIT, it.exit.name)
                }
            }

        fun disconnectIntent(context: android.content.Context): Intent =
            Intent(context, GroupnVpnService::class.java).setAction(ACTION_DISCONNECT)
    }
}
