package tech.mehran.groupn.vpn

import android.app.PendingIntent
import android.content.Intent
import android.content.pm.PackageManager
import android.content.pm.ServiceInfo
import android.net.IpPrefix
import android.net.Network
import android.net.VpnService
import android.os.Build
import android.util.Log
import java.net.InetAddress
import java.util.concurrent.Executors
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.launch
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
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
    private lateinit var networks: PhysicalNetworks
    private lateinit var settings: AppSettings

    @Volatile
    private var underlying: Network? = null
    private var shown: HeroKind? = null

    /** Until when a start keeps the service up while nothing runs yet (the change it was started for). */
    @Volatile
    private var graceUntil = 0L

    private val listener: (Status) -> Unit = { status ->
        val kind = StatusText.of(status, Notifications::clockTime).kind
        Notifications.update(this, status, pausedFlow.value)
        if (settings.alerts.value) Notifications.alert(this, shown, kind)
        shown = kind
        GroupnTileService.refresh(this)
        if (System.currentTimeMillis() > graceUntil && !settings.wanted && !narrow(status)) worker.execute(::finish)
    }

    override fun onCreate() {
        super.onCreate()
        settings = AppSettings.of(this)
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
        NetworkWatch.start(this)
        scope.launch {
            combine(NetworkWatch.now, settings.choice, ::Pair).collect { (now, choice) ->
                worker.execute { follow(now, choice) }
            }
        }
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        goForeground()
        graceUntil = System.currentTimeMillis() + START_GRACE_MILLIS
        alwaysOnFlow.value = AlwaysOn(isAlwaysOn, isLockdownEnabled)
        when (intent?.action) {
            ACTION_KEEP -> Unit
            ACTION_DISCONNECT -> worker.execute {
                settings.wanted = false
                pausedFlow.value = false
                disconnect()
            }
            else -> {
                val selection = intent?.selection()
                worker.execute {
                    settings.wanted = true
                    connect(selection)
                }
            }
        }
        return START_STICKY
    }

    override fun onRevoke() {
        worker.execute {
            settings.wanted = false
            pausedFlow.value = false
            disconnect()
        }
        super.onRevoke()
    }

    override fun onDestroy() {
        scope.cancel()
        CoreRuntime.removeListener(listener)
        CoreRuntime.attach(null)
        networks.stop()
        worker.shutdown()
        super.onDestroy()
    }

    /**
     * "Use GrouPN on": off on a network not chosen while the user wants it on (always rules keep
     * the narrow VPN), and back on when a chosen one returns. Runs on the worker.
     */
    private fun follow(now: NetworkNow, choice: NetworkChoice) {
        if (now is NetworkNow.Wifi && now.name != null) settings.saw(now.name, System.currentTimeMillis())
        if (!settings.wanted || now == NetworkNow.None) return
        val allowed = choice.allows(now)
        val connection = CoreRuntime.status.value?.connection
        when {
            !allowed && !pausedFlow.value -> {
                Log.i(TAG, "not a chosen network; turning off until one returns")
                pausedFlow.value = true
                if (connection !is Connection.Off) runCatching { CoreRuntime.disconnect() }
                Notifications.update(this, CoreRuntime.status.value, paused = true)
            }
            allowed && pausedFlow.value -> {
                Log.i(TAG, "a chosen network is back; connecting")
                pausedFlow.value = false
                connect(null)
            }
        }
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
        if (request.allowedApps.isNotEmpty()) {
            (request.allowedApps + packageName).forEach { name -> takeApp(name) { builder.addAllowedApplication(it) } }
        } else {
            request.disallowedApps.forEach { name -> takeApp(name) { builder.addDisallowedApplication(it) } }
        }
        underlying?.let { builder.setUnderlyingNetworks(arrayOf(it)) }
        builder.establish()?.detachFd() ?: -1
    } catch (error: Exception) {
        Log.e(TAG, "establish failed: ${error.message}")
        -1
    }

    private fun goForeground() {
        val notification = Notifications.running(this, CoreRuntime.status.value, pausedFlow.value)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
            startForeground(Notifications.RUNNING_ID, notification, ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE)
        } else {
            startForeground(Notifications.RUNNING_ID, notification)
        }
    }

    /** An app rule for a package no longer installed is left out, not a failed interface. */
    private fun takeApp(name: String, add: (String) -> Unit) {
        try {
            add(name)
        } catch (_: PackageManager.NameNotFoundException) {
            Log.i(TAG, "$name is not installed; its app rule waits")
        }
    }

    /** Connects, after waiting for a network at boot, retrying as an always-on start needs. */
    private fun connect(selection: Selection?) {
        if (CoreRuntime.status.value?.selection == null) {
            Log.i(TAG, "no bundle imported; nothing to connect")
            finish()
            return
        }
        if (!settings.choice.value.allows(NetworkWatch.now.value)) {
            Log.i(TAG, "not a chosen network; connecting when one returns")
            pausedFlow.value = true
            Notifications.update(this, CoreRuntime.status.value, paused = true)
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
        if (!narrow(CoreRuntime.status.value)) finish()
    }

    /** Off still keeps a narrow VPN for always rules and kept services. */
    private fun narrow(status: Status?): Boolean =
        status != null && (status.alwaysRules > 0u || status.servicesKept > 0u)

    /** Stops the service when nothing runs in the VPN and no chosen network is awaited. */
    private fun finish() {
        if (CoreRuntime.status.value?.connection !is Connection.Off || pausedFlow.value) return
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

        /** Runs the service without connecting: the narrow VPN for always rules and kept services. */
        const val ACTION_KEEP = "tech.mehran.groupn.KEEP"
        private const val START_GRACE_MILLIS = 15_000L
        const val EXTRA_PROFILE = "profile"
        const val EXTRA_EXIT = "exit"
        private const val NETWORK_WAIT_MILLIS = 30_000L
        private const val CONNECT_ATTEMPTS = 3
        private const val RETRY_MILLIS = 3_000L

        private val alwaysOnFlow = MutableStateFlow<AlwaysOn?>(null)

        /** Android's always-on and lockdown for GrouPN, as the service last read them. */
        val alwaysOn: StateFlow<AlwaysOn?> = alwaysOnFlow

        private val pausedFlow = MutableStateFlow(false)

        /** Off by itself on a network the user did not choose, until a chosen one returns. */
        val paused: StateFlow<Boolean> = pausedFlow

        fun connectIntent(context: android.content.Context, selection: Selection?): Intent =
            Intent(context, GroupnVpnService::class.java).setAction(ACTION_CONNECT).apply {
                selection?.let {
                    putExtra(EXTRA_PROFILE, it.profile.name)
                    putExtra(EXTRA_EXIT, it.exit.name)
                }
            }

        fun disconnectIntent(context: android.content.Context): Intent =
            Intent(context, GroupnVpnService::class.java).setAction(ACTION_DISCONNECT)

        fun keepIntent(context: android.content.Context): Intent =
            Intent(context, GroupnVpnService::class.java).setAction(ACTION_KEEP)
    }
}
