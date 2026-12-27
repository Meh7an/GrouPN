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
import kotlinx.coroutines.flow.drop
import kotlinx.coroutines.launch
import tech.mehran.groupn.MainActivity
import tech.mehran.groupn.core.CoreRuntime
import tech.mehran.groupn.core.VpnHost
import tech.mehran.groupn.ui.AlwaysOn
import tech.mehran.groupn.ui.HeroKind
import tech.mehran.groupn.ui.Hubs
import tech.mehran.groupn.ui.StatusText
import tech.mehran.groupn.update.AppUpdates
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
    private lateinit var screen: ScreenWatch
    private lateinit var settings: AppSettings

    @Volatile
    private var underlying: Network? = null
    private var shown: HeroKind? = null
    private var shownHub: String? = null
    private val hubAlerts = HubAlerts()

    /** Whether the hubs are off until a chosen network returns. Used on the worker alone. */
    private var held = false

    /**
     * Whether the hubs beside the selected one come back as the user left them: once GrouPN was
     * turned on since this service started, and not while it only keeps the narrow VPN. Used on
     * the worker alone.
     */
    private var bringsOthers = false

    /** Until when a start keeps the service up while nothing runs yet (the change it was started for). */
    @Volatile
    private var graceUntil = 0L

    private val listener: (Status) -> Unit = { status ->
        val kind = StatusText.of(status, Notifications::clockTime).kind
        Notifications.update(this, status, pausedFlow.value)
        // Selecting a hub that is down or up is no outage of the VPN, nor its end.
        val hub = status.hubs.firstOrNull { it.selected }?.id
        if (shownHub != null && shownHub != hub) {
            Notifications.dismissAlert(this)
        } else if (settings.alerts.value) {
            Notifications.alert(this, shown, kind)
        }
        shown = kind
        shownHub = hub
        hubAlerts.next(status.hubs).forEach { tell(it, status) }
        GroupnTileService.refresh(this)
        val runs = settings.wanted || HubRun.narrow(status) || HubRun.othersRun(status)
        if (System.currentTimeMillis() > graceUntil && !runs) worker.execute(::settle)
    }

    /** Alerts about a hub beside the selected one, under the same setting as the VPN's. */
    private fun tell(alert: HubAlert, status: Status) {
        if (alert.change == HubChange.GONE) {
            Notifications.dismissHubAlert(this, alert.id)
            return
        }
        if (!settings.alerts.value) return
        val connected = status.hubs.firstOrNull { it.selected && it.connection is Connection.Connected }?.name
        // The rules are the core's, which must not be asked from within its own status call.
        scope.launch(Dispatchers.IO) {
            val rules = runCatching { Hubs.rulesThrough(CoreRuntime.rules(), alert.id) }.getOrDefault(0)
            val (title, body) = HubAlerts.text(alert, connected, rules)
            Notifications.hubAlert(this@GroupnVpnService, alert.id, title, body)
        }
    }

    override fun onCreate() {
        super.onCreate()
        settings = AppSettings.of(this)
        Notifications.createChannels(this)
        CoreRuntime.start(this)
        CoreRuntime.attach(this)
        CoreRuntime.addListener(listener)
        LocalNetworkPermission.refresh(this)
        networks = PhysicalNetworks(this) { network, physical ->
            underlying = network
            setUnderlyingNetworks(network?.let { arrayOf(it) })
            runCatching { CoreRuntime.setNetwork(physical) }
                .onFailure { Log.w(TAG, "the core refused the network: ${it.message}") }
        }
        networks.start()
        scope.launch {
            LocalNetworkPermission.held.drop(1).collect { worker.execute(networks::report) }
        }
        screen = ScreenWatch(this, CoreRuntime::setScreenOn)
        screen.start()
        AppUpdates.start(this)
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
            ACTION_CONNECT -> {
                val selection = intent.selection()
                worker.execute {
                    settings.wanted = true
                    connect(selection)
                }
            }
            ACTION_CONNECT_OTHERS -> worker.execute(::bringBack)
            else -> worker.execute {
                if (HubRun.startsOthersOnly(settings.wanted, CoreRuntime.hubsLeftOn().others)) {
                    bringBack()
                } else {
                    settings.wanted = true
                    connect(null)
                }
            }
        }
        return START_STICKY
    }

    /** Android gave the VPN to another app or took the consent back: every hub goes off. */
    override fun onRevoke() {
        worker.execute {
            settings.wanted = false
            pausedFlow.value = false
            held = false
            bringsOthers = false
            runCatching { CoreRuntime.holdHubs(withSelected = false) }
                .onFailure { Log.w(TAG, "turning the other hubs off failed: ${it.message}") }
            disconnect()
        }
        super.onRevoke()
    }

    override fun onDestroy() {
        scope.cancel()
        CoreRuntime.removeListener(listener)
        CoreRuntime.attach(null)
        networks.stop()
        screen.stop()
        worker.execute(CoreRuntime::holdDetached)
        worker.shutdown()
        super.onDestroy()
    }

    override fun hubsChanged() {
        runCatching { worker.execute(::settle) }
    }

    /**
     * "Use GrouPN on": off on a network not chosen while the user left a hub on (always rules keep
     * the narrow VPN), and back on when a chosen one returns. Runs on the worker.
     */
    private fun follow(now: NetworkNow, choice: NetworkChoice) {
        if (now is NetworkNow.Wifi && now.name != null) settings.saw(now.name, System.currentTimeMillis())
        when (HubRun.step(now, choice, waits(), held)) {
            NetworkStep.HOLD -> {
                Log.i(TAG, "not a chosen network; turning off until one returns")
                hold()
            }
            NetworkStep.RETURN -> {
                Log.i(TAG, "a chosen network is back; connecting")
                bringBack()
            }
            NetworkStep.STAY -> Unit
        }
    }

    /** Whether the user left on a hub that this service runs. */
    private fun waits(): Boolean = settings.wanted || (bringsOthers && CoreRuntime.hubsLeftOn().others)

    /** Turns every hub off until a chosen network returns. */
    private fun hold() {
        held = true
        pausedFlow.value = settings.wanted
        val selectedRuns = CoreRuntime.now()?.connection !is Connection.Off
        runCatching { CoreRuntime.holdHubs(withSelected = selectedRuns) }
            .onFailure { Log.w(TAG, "turning the hubs off failed: ${it.message}") }
        Notifications.update(this, CoreRuntime.status.value, pausedFlow.value)
    }

    /** Turns the hubs off for the network now, if it is not a chosen one; whether it is not. */
    private fun heldByNetwork(): Boolean {
        val held = !settings.choice.value.allows(NetworkWatch.now.value)
        if (held) {
            Log.i(TAG, "not a chosen network; connecting when one returns")
            hold()
        } else {
            this.held = false
            pausedFlow.value = false
        }
        return held
    }

    /** Turns on every hub the user left on. */
    private fun bringBack() {
        bringsOthers = true
        if (settings.wanted && CoreRuntime.now()?.connection is Connection.Off) {
            connect(null)
            return
        }
        if (heldByNetwork()) return
        waitForNetwork()
        releaseOthers()
        settle()
    }

    private fun releaseOthers() {
        bringsOthers = true
        runCatching { CoreRuntime.releaseHubs() }
            .onFailure { Log.w(TAG, "turning the other hubs on failed: ${it.message}") }
    }

    override fun establish(request: TunRequest): Int = try {
        val builder = Builder()
            .setSession(SESSION)
            .setMtu(request.mtu.toInt())
            // As metered as the network under it; without this every app sees a metered network.
            .setMetered(false)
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
        request.searchDomains.forEach { builder.addSearchDomain(it) }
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

    /** Connects the selected hub, then turns on the others the user left on, whether it did or not. */
    private fun connect(selection: Selection?) {
        if (CoreRuntime.status.value?.selection == null) {
            Log.i(TAG, "no bundle imported; nothing to connect")
            finish()
            return
        }
        bringsOthers = true
        runCatching { CoreRuntime.leaveOn() }
        if (heldByNetwork()) return
        waitForNetwork()
        val connected = connectSelected(selection)
        releaseOthers()
        if (!connected) finish()
    }

    /** At boot the service starts before the network is there. */
    private fun waitForNetwork() {
        if (!networks.waitForResolvers(NETWORK_WAIT_MILLIS)) {
            Log.w(TAG, "no physical network after ${NETWORK_WAIT_MILLIS / 1000} s; trying anyway")
        }
    }

    /** Connects the selected hub, retrying as an always-on start needs; whether it did. */
    private fun connectSelected(selection: Selection?): Boolean {
        repeat(CONNECT_ATTEMPTS) { attempt ->
            try {
                CoreRuntime.connect(selection)
                return true
            } catch (error: Exception) {
                Log.w(TAG, "connect attempt ${attempt + 1} failed: ${error.message}")
                Thread.sleep(RETRY_MILLIS)
            }
        }
        return false
    }

    /** Disconnects the selected hub; the others stay as they are. */
    private fun disconnect() {
        runCatching { CoreRuntime.disconnect() }
            .onFailure { Log.w(TAG, "disconnect failed: ${it.message}") }
        settle()
    }

    /** Stops waiting for a network once no hub is left on, and the service once nothing runs. */
    private fun settle() {
        if (held && !waits()) held = false
        pausedFlow.value = held && settings.wanted
        if (!HubRun.narrow(CoreRuntime.now())) finish()
    }

    /** Stops the service when no hub runs in the VPN and no chosen network is awaited. */
    private fun finish() {
        val status = CoreRuntime.now()
        if (status?.connection !is Connection.Off || HubRun.othersRun(status) || held) return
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

        /** Turns on the hubs the user left on, for one beside the selected hub just turned on. */
        const val ACTION_CONNECT_OTHERS = "tech.mehran.groupn.CONNECT_OTHERS"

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

        /** The selected hub is off by itself on a network not chosen, until a chosen one returns. */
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

        fun connectOthersIntent(context: android.content.Context): Intent =
            Intent(context, GroupnVpnService::class.java).setAction(ACTION_CONNECT_OTHERS)

        fun keepIntent(context: android.content.Context): Intent =
            Intent(context, GroupnVpnService::class.java).setAction(ACTION_KEEP)
    }
}
