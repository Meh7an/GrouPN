package tech.mehran.groupn

import android.Manifest
import android.app.Activity
import android.app.Application
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.content.pm.ApplicationInfo
import android.content.pm.PackageManager
import android.graphics.drawable.Drawable
import android.net.ConnectivityManager
import android.net.NetworkCapabilities
import android.net.Uri
import android.net.VpnService
import android.os.Build
import android.os.Bundle
import android.provider.Settings
import android.service.quicksettings.TileService
import androidx.activity.ComponentActivity
import androidx.activity.compose.BackHandler
import androidx.activity.compose.LocalActivity
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.activity.viewModels
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Surface
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.core.content.FileProvider
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.compose.LifecycleResumeEffect
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.viewModelScope
import java.io.File
import java.util.concurrent.ConcurrentHashMap
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import tech.mehran.groupn.core.CoreRuntime
import tech.mehran.groupn.ui.AddServiceScreen
import tech.mehran.groupn.ui.AddressChange
import tech.mehran.groupn.ui.AddressSheet
import tech.mehran.groupn.ui.AnotherVpn
import tech.mehran.groupn.ui.AnotherVpnDialog
import tech.mehran.groupn.ui.AppCatalog
import tech.mehran.groupn.ui.AppModel
import tech.mehran.groupn.ui.AppPickerModel
import tech.mehran.groupn.ui.AppPickerScreen
import tech.mehran.groupn.ui.Background
import tech.mehran.groupn.ui.Detail
import tech.mehran.groupn.ui.DiagnosticsScreen
import tech.mehran.groupn.ui.ExitSheet
import tech.mehran.groupn.ui.FloatingAddButton
import tech.mehran.groupn.ui.HubReviewScreen
import tech.mehran.groupn.ui.Devices
import tech.mehran.groupn.ui.Hubs
import tech.mehran.groupn.ui.HubsActions
import tech.mehran.groupn.ui.HubsModel
import tech.mehran.groupn.ui.HubsScreen
import tech.mehran.groupn.ui.InstalledApp
import tech.mehran.groupn.ui.LicensesScreen
import tech.mehran.groupn.ui.Loaded
import tech.mehran.groupn.ui.LocalNetwork
import tech.mehran.groupn.ui.LocalNetworkAccess
import tech.mehran.groupn.ui.LocalNetworkModel
import tech.mehran.groupn.ui.LocalNetworkPage
import tech.mehran.groupn.ui.LocalNetworkPermit
import tech.mehran.groupn.ui.LocalNetworkSection
import tech.mehran.groupn.ui.NOTICES
import tech.mehran.groupn.ui.MainScreen
import tech.mehran.groupn.ui.ModeSwitchDialog
import tech.mehran.groupn.ui.NetworkModel
import tech.mehran.groupn.ui.NetworkScreen
import tech.mehran.groupn.ui.PeerDetailScreen
import tech.mehran.groupn.ui.PeerNames
import tech.mehran.groupn.ui.PeersTab
import tech.mehran.groupn.ui.PermissionSheet
import tech.mehran.groupn.ui.Permissions
import tech.mehran.groupn.ui.Request
import tech.mehran.groupn.ui.ReviewScreen
import tech.mehran.groupn.ui.RuleActions
import tech.mehran.groupn.ui.RuleSheet
import tech.mehran.groupn.ui.RulesMenu
import tech.mehran.groupn.ui.RulesModel
import tech.mehran.groupn.ui.RulesTab
import tech.mehran.groupn.ui.ScanScreen
import tech.mehran.groupn.ui.Screen
import tech.mehran.groupn.ui.ServicesTab
import tech.mehran.groupn.ui.SettingsScreen
import tech.mehran.groupn.ui.Sheet
import tech.mehran.groupn.ui.StatusMenu
import tech.mehran.groupn.ui.StatusTab
import tech.mehran.groupn.ui.StatusText
import tech.mehran.groupn.ui.Tab
import tech.mehran.groupn.ui.VpnPermissionScreen
import tech.mehran.groupn.ui.VpnRefusedScreen
import tech.mehran.groupn.ui.WrongBundleScreen
import tech.mehran.groupn.ui.networkCard
import tech.mehran.groupn.ui.networkName
import tech.mehran.groupn.ui.runsOnLine
import tech.mehran.groupn.ui.theme.GroupnTheme
import tech.mehran.groupn.update.AppUpdates
import tech.mehran.groupn.vpn.AppSettings
import tech.mehran.groupn.vpn.GroupnVpnService
import tech.mehran.groupn.vpn.LocalNetworkPermission
import tech.mehran.groupn.vpn.NetworkWatch
import tech.mehran.groupn.vpn.Notifications
import tech.mehran.groupn.vpn.PrivateDns
import tech.mehran.groupn.vpn.VpnRestart
import uniffi.mobile_core.Status

class MainActivity : ComponentActivity() {
    private val holder: ModelHolder by viewModels()

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        if (savedInstanceState == null) follow(intent)
        setContent {
            GroupnTheme {
                Surface(Modifier.fillMaxSize(), color = MaterialTheme.colorScheme.background) {
                    GroupnApp(holder, close = ::finish)
                }
            }
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        follow(intent)
    }

    /** A long press on the quick-settings tile opens Hubs, an update's notification Settings. */
    private fun follow(intent: Intent) {
        if (intent.action == TileService.ACTION_QS_TILE_PREFERENCES) holder.model.openHubs()
        if (AppUpdates.follow(this, intent)) holder.model.openSettings()
    }
}

/** Keeps the models and the started core across configuration changes. */
class ModelHolder(application: Application) : AndroidViewModel(application) {
    val model: AppModel
    val background: Background = { block -> viewModelScope.launch(Dispatchers.IO) { block() } }
    val hubs: HubsModel
    val network: NetworkModel
    val rules: RulesModel
    val catalog = PackageCatalog(application)
    val settings = AppSettings.of(application)
    val permissions = AndroidPermissions(application)
    val localNetwork = LocalNetworkModel(CoreRuntime, background)

    /** Here, as [AppModel.screen] is: both outlive a rotation. */
    private val pickerFlow = MutableStateFlow<AppPickerModel?>(null)
    val picker: StateFlow<AppPickerModel?> = pickerFlow

    init {
        CoreRuntime.start(application)
        NetworkWatch.start(application)
        PrivateDns.start(application)
        model = AppModel(CoreRuntime, CoreRuntime, permissions, background)
        hubs = HubsModel(CoreRuntime, background)
        network = NetworkModel(CoreRuntime, background)
        rules = RulesModel(CoreRuntime, background)
        viewModelScope.launch { CoreRuntime.status.collect { status -> status?.let(hubs::apply) } }
        model.open()
        VpnRestart.run(application)
        AppUpdates.start(application)
    }

    /** Opens the app picker on the apps that have a rule now. */
    fun openPicker() {
        val chosen = rules.rules.value.filter { it.app }.map { it.value }
        val own = getApplication<Application>().packageName
        pickerFlow.value = AppPickerModel(catalog, background, chosen, own).also { it.load() }
        model.open(Screen.AppPicker)
    }
}

/** The installed applications, through the package manager; icons and labels cached. */
class PackageCatalog(private val context: Context) : AppCatalog {
    private val icons = ConcurrentHashMap<String, Drawable>()
    private val labels = ConcurrentHashMap<String, String>()

    override fun installed(): List<InstalledApp> {
        val manager = context.packageManager
        return manager.getInstalledApplications(0).map { info ->
            val label = manager.getApplicationLabel(info).toString()
            labels[info.packageName] = label
            val system = info.flags and (ApplicationInfo.FLAG_SYSTEM or ApplicationInfo.FLAG_UPDATED_SYSTEM_APP) != 0 &&
                manager.getLaunchIntentForPackage(info.packageName) == null
            InstalledApp(label, info.packageName, system)
        }
    }

    fun icon(packageName: String): Drawable? = icons[packageName] ?: runCatching {
        context.packageManager.getApplicationIcon(packageName)
    }.getOrNull()?.also { icons[packageName] = it }

    fun label(packageName: String): String? = labels[packageName] ?: runCatching {
        val manager = context.packageManager
        manager.getApplicationLabel(manager.getApplicationInfo(packageName, 0)).toString()
    }.getOrNull()?.also { labels[packageName] = it }
}

/** The permissions as Android reports them; the sheets are asked once each. */
class AndroidPermissions(private val context: Context) : Permissions {
    private val asked = context.getSharedPreferences("asked", Context.MODE_PRIVATE)

    override fun needsLocalNetwork(): Boolean = !LocalNetworkPermission.isHeld(context) && once(KEY_LOCAL_NETWORK)

    /**
     * What Settings offers for the local network. Android says that it would explain itself while
     * it still asks, except before the first time, which the app has to remember.
     */
    fun localNetworkAccess(activity: Activity?): LocalNetworkAccess = when {
        LocalNetworkPermission.isHeld(context) -> LocalNetworkAccess.ALLOWED
        !asked.getBoolean(KEY_LOCAL_NETWORK_DIALOG, false) -> LocalNetworkAccess.ASK
        activity?.shouldShowRequestPermissionRationale(LocalNetworkPermission.NAME) == true -> LocalNetworkAccess.ASK
        else -> LocalNetworkAccess.SETTINGS
    }

    /** Android's own dialog for the local network is about to show. */
    fun localNetworkAsked() = asked.edit().putBoolean(KEY_LOCAL_NETWORK_DIALOG, true).apply()

    override fun needsVpnConsent(): Boolean = VpnService.prepare(context) != null

    override fun shouldAskNotifications(): Boolean {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU) return false
        if (granted(Manifest.permission.POST_NOTIFICATIONS)) return false
        return once(KEY_NOTIFICATIONS)
    }

    /**
     * Another app's VPN is up when the phone's default network is a VPN while GrouPN has none.
     * Android does not say whose; it is named when exactly one other app offers a VPN service.
     */
    override fun anotherVpn(): AnotherVpn? {
        val connectivity = context.getSystemService(ConnectivityManager::class.java)
        val caps = connectivity.getNetworkCapabilities(connectivity.activeNetwork) ?: return null
        if (!caps.hasTransport(NetworkCapabilities.TRANSPORT_VPN)) return null
        val manager = context.packageManager
        val others = manager.queryIntentServices(Intent(VpnService.SERVICE_INTERFACE), 0)
            .map { it.serviceInfo.packageName }
            .distinct()
            .filter { it != context.packageName }
        val name = others.singleOrNull()?.let { other ->
            runCatching { manager.getApplicationLabel(manager.getApplicationInfo(other, 0)).toString() }.getOrNull()
        }
        return AnotherVpn(name)
    }

    private fun granted(permission: String) =
        context.checkSelfPermission(permission) == PackageManager.PERMISSION_GRANTED

    private fun once(key: String): Boolean {
        if (asked.getBoolean(key, false)) return false
        asked.edit().putBoolean(key, true).apply()
        return true
    }

    companion object {
        /** The sheet before Connect was shown. */
        private const val KEY_LOCAL_NETWORK = "local_network"

        /** Android's dialog was shown, which the sheet can be left without. */
        private const val KEY_LOCAL_NETWORK_DIALOG = "local_network_dialog"
        private const val KEY_NOTIFICATIONS = "notifications"
    }
}

private const val MAX_BUNDLE_BYTES = 64 * 1024
private const val MAX_RULES_BYTES = 1024 * 1024
private const val RULES_FILE_NAME = "groupn-rules.txt"
private const val DIAGNOSTICS_FOLDER = "diagnostics"

@Composable
private fun GroupnApp(holder: ModelHolder, close: () -> Unit) {
    val model = holder.model
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val snackbar = remember { SnackbarHostState() }
    val screen by model.screen.collectAsStateWithLifecycle()
    val tab by model.tab.collectAsStateWithLifecycle()
    val sheet by model.sheet.collectAsStateWithLifecycle()
    val request by model.request.collectAsStateWithLifecycle()
    val error by model.error.collectAsStateWithLifecycle()
    val anotherVpn by model.anotherVpn.collectAsStateWithLifecycle()
    val status by CoreRuntime.status.collectAsStateWithLifecycle()
    val alwaysOn by GroupnVpnService.alwaysOn.collectAsStateWithLifecycle()
    val paused by GroupnVpnService.paused.collectAsStateWithLifecycle()
    val networkNow by NetworkWatch.now.collectAsStateWithLifecycle()
    val choice by holder.settings.choice.collectAsStateWithLifecycle()
    val seen by holder.settings.seen.collectAsStateWithLifecycle()
    val alerts by holder.settings.alerts.collectAsStateWithLifecycle()
    var cameraAllowed by remember {
        mutableStateOf(context.checkSelfPermission(Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED)
    }
    var locationAllowed by remember { mutableStateOf(locationGranted(context)) }
    var exitSheet by remember { mutableStateOf(false) }
    var addressChange by remember { mutableStateOf<AddressChange?>(null) }
    val picker by holder.picker.collectAsStateWithLifecycle()
    var sharing by remember { mutableStateOf(false) }

    val say: (String) -> Unit = { text -> scope.launch { snackbar.showSnackbar(text) } }
    val camera = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { cameraAllowed = it }
    val activity = LocalActivity.current
    var localNetworkAccess by remember { mutableStateOf(holder.permissions.localNetworkAccess(activity)) }
    val readLocalNetwork = {
        localNetworkAccess = holder.permissions.localNetworkAccess(activity)
        LocalNetworkPermission.refresh(context)
    }
    // The user may come back from Android's settings, where the permission can change.
    LifecycleResumeEffect(Unit) {
        readLocalNetwork()
        onPauseOrDispose {}
    }
    val localNetwork = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) {
        readLocalNetwork()
        model.localNetworkDone()
    }
    // Asked again from Settings, Peers or Services, where nothing connects after it.
    val localNetworkAgain = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) {
        readLocalNetwork()
    }
    val localNetworkPermit = LocalNetworkPermit(
        localNetworkAccess,
        allow = {
            holder.permissions.localNetworkAsked()
            localNetworkAgain.launch(LocalNetworkPermission.NAME)
        },
        openAppSettings = {
            val app = Uri.fromParts("package", context.packageName, null)
            context.startActivity(Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, app))
        },
    )
    val nameList by holder.network.names.collectAsStateWithLifecycle()
    val hasDnsProvider by PrivateDns.hasProvider.collectAsStateWithLifecycle()
    val names = PeerNames(nameList, hasDnsProvider)
    val notifications = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) {
        model.requestDone()
    }
    val vpn = rememberLauncherForActivityResult(ActivityResultContracts.StartActivityForResult()) { result ->
        model.vpnAnswered(result.resultCode == android.app.Activity.RESULT_OK)
    }
    val file = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        uri?.let { readFile(context, it, MAX_BUNDLE_BYTES) }?.let(model::read)
    }
    val rulesIn = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        val bytes = uri?.let { readFile(context, it, MAX_RULES_BYTES) }
        when {
            uri == null -> Unit
            bytes == null -> say(Strings.importFailed2(Strings.UNKNOWN))
            else -> holder.rules.import(bytes.decodeToString())
        }
    }
    val rulesOut = rememberLauncherForActivityResult(ActivityResultContracts.CreateDocument("text/plain")) { uri ->
        uri ?: return@rememberLauncherForActivityResult
        scope.launch {
            val done = withContext(Dispatchers.IO) {
                runCatching {
                    val text = holder.rules.export()
                    context.contentResolver.openOutputStream(uri)?.use { it.write(text.toByteArray()) }
                }
            }
            say(done.fold({ Strings.EXPORTED }, { Strings.exportFailed(it.message.orEmpty()) }))
        }
    }
    val backgroundLocation = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) {
        NetworkWatch.refresh()
    }
    val location = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
        locationAllowed = granted
        NetworkWatch.refresh()
        if (granted && Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            backgroundLocation.launch(Manifest.permission.ACCESS_BACKGROUND_LOCATION)
        }
    }
    val openFile = { file.launch(arrayOf("*/*")) }
    val openVpnSettings = { context.startActivity(Intent(Settings.ACTION_VPN_SETTINGS)) }
    val ruleRecords by holder.rules.rules.collectAsStateWithLifecycle()

    BackHandler { if (!model.back()) close() }

    LaunchedEffect(request) {
        when (val now = request) {
            Request.LocalNetwork -> {
                holder.permissions.localNetworkAsked()
                localNetwork.launch(LocalNetworkPermission.NAME)
            }
            Request.Vpn -> {
                val consent = VpnService.prepare(context)
                if (consent == null) model.vpnAnswered(true) else vpn.launch(consent)
            }
            Request.Notifications -> notifications.launch(Manifest.permission.POST_NOTIFICATIONS)
            is Request.StartVpn -> {
                context.startForegroundService(GroupnVpnService.connectIntent(context, now.selection))
                model.requestDone()
            }
            is Request.ConnectHub -> {
                holder.hubs.connect(now.id)
                model.requestDone()
            }
            Request.StopVpn -> {
                context.startForegroundService(GroupnVpnService.disconnectIntent(context))
                model.requestDone()
            }
            null -> Unit
        }
    }

    val hubsNow = status?.hubs.orEmpty()
    LaunchedEffect(Hubs.naming(hubsNow)) { holder.network.refreshNames() }
    val shownNow = listOf(screen, tab, Hubs.standing(hubsNow))
    val canRead = localNetworkAccess == LocalNetworkAccess.ALLOWED && hubsNow.any(Hubs::usesLan)
    var lastShown by remember { mutableStateOf<List<Any?>?>(null) }
    LaunchedEffect(shownNow, canRead) {
        // The same lists again: only once they can be read, as after connecting or the permission.
        if (shownNow == lastShown) {
            if (!canRead) return@LaunchedEffect
            holder.network.forgetFailures()
        }
        lastShown = shownNow
        holder.network.showHubs(hubsNow)
        // The Hubs page says how many rules use each hub.
        if (screen == Screen.Hubs) holder.rules.refresh()
        if (screen is Screen.Peer) holder.network.refreshDevices()
        if (screen != Screen.Status) return@LaunchedEffect
        when (tab) {
            // Without Android's permission a hub isn't asked: the call would hang, and a read after
            // the permission is given would wait for it.
            Tab.PEERS -> if (LocalNetwork.inPlaceOfPeers(hubsNow, localNetworkAccess) == null) holder.network.refreshDevices()
            Tab.SERVICES -> {
                holder.network.refreshLocalServices()
                if (LocalNetwork.inPlaceOfServices(hubsNow, localNetworkAccess) == null) {
                    holder.network.refreshServices()
                    holder.network.refreshPeers()
                }
            }
            Tab.RULES -> holder.rules.refresh()
            Tab.STATUS -> Unit
        }
    }

    when (val shown = screen) {
        Screen.Scan -> ScanScreen(
            cameraAllowed = cameraAllowed,
            askCamera = { camera.launch(Manifest.permission.CAMERA) },
            openFile = openFile,
            scanned = model::read,
            back = status?.selection?.let { { model.back() } },
        )
        is Screen.AddHub -> {
            val hubs by holder.hubs.page.collectAsStateWithLifecycle()
            HubReviewScreen(
                shown.review,
                selected = hubs.hubs.firstOrNull { it.selected }?.name.orEmpty(),
                limit = if (hubs.isFull) Strings.hubLimit(hubs.max) else null,
                backLabel = model.importBackLabel,
                back = { model.back() },
                typeName = model::nameHub,
                import = model::importHub,
            )
        }
        Screen.Hubs -> {
            val hubs by holder.hubs.page.collectAsStateWithLifecycle()
            val actions = remember(holder) {
                HubsActions(
                    back = { model.back() },
                    openTab = model::openTab,
                    add = model::openImport,
                    select = holder.hubs::select,
                    connect = model::connectHub,
                    disconnect = holder.hubs::disconnect,
                    copyAddress = { address ->
                        context.getSystemService(ClipboardManager::class.java)
                            .setPrimaryClip(ClipData.newPlainText(Strings.MY_ADDRESS, address))
                        say(Strings.addressCopied(address))
                    },
                    openRename = holder.hubs::openRename,
                    typeName = holder.hubs::typeName,
                    saveName = holder.hubs::saveName,
                    openRemove = holder.hubs::openRemove,
                    confirmRemove = holder.hubs::confirmRemove,
                    closeDialogs = holder.hubs::closeDialogs,
                )
            }
            HubsScreen(hubs, ruleRecords, if (paused) "${Strings.PAUSED_TITLE}. ${Strings.PAUSED_BODY}" else null, snackbar, actions)
        }
        is Screen.Review -> ReviewScreen(
            shown.preview,
            shown.profile,
            error,
            back = { model.back() },
            pick = model::pickProfile,
            import = model::importAndConnect,
        )
        is Screen.WrongBundle -> WrongBundleScreen(shown.preview, scanAgain = model::scanAgain, openFile = openFile)
        Screen.VpnPermission -> VpnPermissionScreen(model::askVpnNow)
        Screen.VpnRefused -> VpnRefusedScreen(model::askVpnNow, openVpnSettings)
        Screen.Settings -> SettingsScreen(
            alwaysOn,
            choice,
            alerts,
            back = { model.back() },
            openVpnSettings = openVpnSettings,
            openNetwork = { model.open(Screen.Network) },
            setAlerts = holder.settings::setAlerts,
            version = remember { runCatching { context.packageManager.getPackageInfo(context.packageName, 0).versionName }.getOrNull() },
            openLicenses = { model.open(Screen.Licenses) },
            localNetwork = {
                val pending by holder.localNetwork.pending.collectAsStateWithLifecycle()
                val failed by holder.localNetwork.error.collectAsStateWithLifecycle()
                val on = pending ?: (status?.lanDirect == true)
                LocalNetworkSection(
                    on,
                    LocalNetwork.notes(status, localNetworkAccess, on),
                    localNetworkAccess,
                    failed,
                    change = holder.localNetwork::set,
                    allow = localNetworkPermit.allow,
                    openAppSettings = localNetworkPermit.openAppSettings,
                )
            },
            updates = { AppUpdates.Section() },
        )
        Screen.Licenses -> LicensesScreen(
            load = { withContext(Dispatchers.IO) { runCatching { context.assets.open(NOTICES).bufferedReader().use { it.readText() } }.getOrNull() } },
            back = { model.back() },
        )
        Screen.Network -> NetworkScreen(
            networkNow,
            choice,
            seen,
            needsLocation = !locationAllowed,
            change = holder.settings::setChoice,
            askLocation = { location.launch(Manifest.permission.ACCESS_FINE_LOCATION) },
            back = { model.back() },
        )
        Screen.Diagnostics -> DiagnosticsScreen(
            diagnostics(context, status, networkNow, alwaysOn),
            copy = {
                val text = diagnostics(context, status, networkNow, alwaysOn).joinToString("\n") { "${it.label}: ${it.value}" }
                context.getSystemService(ClipboardManager::class.java).setPrimaryClip(ClipData.newPlainText(Strings.DIAGNOSTICS, text))
                say(Strings.DETAILS_COPIED)
            },
            share = {
                sharing = true
                scope.launch {
                    val shared = withContext(Dispatchers.IO) { runCatching { diagnosticsFile(context) } }
                    sharing = false
                    shared.fold(
                        { uri -> context.startActivity(Intent.createChooser(shareIntent(uri), Strings.SHARE_LOGS)) },
                        { say(Strings.shareFailed(it.message.orEmpty())) },
                    )
                }
            },
            sharing = sharing,
            back = { model.back() },
        )
        is Screen.Peer -> {
            val devices by holder.network.devices.collectAsStateWithLifecycle()
            val services by holder.network.services.collectAsStateWithLifecycle()
            val list = (devices as? Loaded.Ready)?.value
            val device = list?.let { Devices.find(it, shown.keys) }
            LaunchedEffect(shown, Hubs.standing(hubsNow), canRead) { holder.network.refreshServices() }
            if (device == null) {
                LaunchedEffect(Unit) { model.back() }
            } else {
                PeerDetailScreen(
                    Devices.page(status, list, device, names),
                    Devices.services(services, status),
                    back = { model.back() },
                    checkAgain = holder.network::refreshServices,
                    openNetworkSettings = { context.startActivity(Intent(Settings.ACTION_WIRELESS_SETTINGS)) },
                )
            }
        }
        Screen.AddService -> AddServiceScreen(save = holder.network::addLocal, close = { model.back() })
        Screen.AppPicker -> picker?.let { pick ->
            val apps by pick.apps.collectAsStateWithLifecycle()
            val chosen by pick.chosen.collectAsStateWithLifecycle()
            val query by pick.query.collectAsStateWithLifecycle()
            val system by pick.showSystem.collectAsStateWithLifecycle()
            val mode by holder.rules.mode.collectAsStateWithLifecycle()
            AppPickerScreen(
                mode,
                apps,
                chosen,
                query,
                system,
                icons = holder.catalog::icon,
                search = pick::search,
                toggle = pick::toggle,
                setShowSystem = pick::showSystem,
                save = {
                    holder.rules.saveApps(chosen.sorted())
                    model.back()
                },
                close = { model.back() },
            )
        }
        Screen.Status -> status?.let { now ->
            Tabs(holder, now, tab, paused, networkNow, choice, names, localNetworkPermit, error, snackbar, say,
                openExit = { exitSheet = true },
                openAddress = {
                    now.address?.let { address ->
                        addressChange = AddressChange(CoreRuntime, holder.background, address).also { it.load() }
                    }
                },
                openPicker = holder::openPicker,
                importRules = { rulesIn.launch(arrayOf("text/*", "application/octet-stream")) },
                exportRules = { rulesOut.launch(RULES_FILE_NAME) },
            )
        }
    }

    if (exitSheet) {
        status?.selection?.let { selection ->
            ExitSheet(selection, status?.exits.orEmpty(), pick = model::selectExit, close = { exitSheet = false })
        }
    }
    addressChange?.let { change -> AddressSheet(change, close = { addressChange = null }) }
    val ruleForm by holder.rules.form.collectAsStateWithLifecycle()
    ruleForm?.let { form ->
        RuleSheet(
            form,
            status?.hubs.orEmpty(),
            edit = holder.rules::edit,
            save = holder.rules::saveForm,
            chooseApps = holder::openPicker,
            close = holder.rules::closeForm,
        )
    }
    anotherVpn?.let { other ->
        AnotherVpnDialog(other.name, openVpnSettings = { model.dismissAnotherVpn(); openVpnSettings() }, cancel = model::dismissAnotherVpn)
    }
    sheet?.let { shown ->
        when (shown) {
            Sheet.LOCAL_NETWORK -> PermissionSheet(shown, model::continueLocalNetwork, model::localNetworkDone)
            Sheet.NOTIFICATIONS -> PermissionSheet(shown, model::allowNotifications, model::dismissSheet)
        }
    }
    AppUpdates.Sheets()
}

/** The four tabs in their frame, each with its own top bar actions. */
@Composable
private fun Tabs(
    holder: ModelHolder,
    status: Status,
    tab: Tab,
    paused: Boolean,
    networkNow: tech.mehran.groupn.vpn.NetworkNow,
    choice: tech.mehran.groupn.vpn.NetworkChoice,
    names: PeerNames,
    localNetwork: LocalNetworkPermit,
    error: String?,
    snackbar: SnackbarHostState,
    say: (String) -> Unit,
    openExit: () -> Unit,
    openAddress: () -> Unit,
    openPicker: () -> Unit,
    importRules: () -> Unit,
    exportRules: () -> Unit,
) {
    val model = holder.model
    val networkMessage by holder.network.message.collectAsStateWithLifecycle()
    val rulesMessage by holder.rules.message.collectAsStateWithLifecycle()
    LaunchedEffect(networkMessage) { networkMessage?.let { say(it); holder.network.dismissMessage() } }
    LaunchedEffect(rulesMessage) { rulesMessage?.let { say(it); holder.rules.dismissMessage() } }
    val title = if (tab == Tab.STATUS) Strings.APP else tab.label
    val hub = Hubs.selectedName(status)
    val addRule: () -> Unit = { holder.rules.openForm() }
    MainScreen(
        tab,
        select = model::openTab,
        title = title,
        snackbar = snackbar,
        actions = {
            when (tab) {
                Tab.STATUS -> StatusMenu(model::openHubs, model::openImport, { model.open(Screen.Diagnostics) }, model::openSettings)
                Tab.RULES -> RulesMenu(importRules, exportRules)
                else -> Unit
            }
        },
        floating = {
            val rules by holder.rules.rules.collectAsStateWithLifecycle()
            if (tab == Tab.RULES && rules.isNotEmpty()) FloatingAddButton(Strings.ADD_RULE, addRule)
        },
    ) {
        when (tab) {
            Tab.STATUS -> {
                val text = StatusText.of(status, Notifications::clockTime)
                    .let { if (paused) it.copy(button = Strings.TURN_OFF) else it }
                StatusTab(
                    status,
                    text,
                    error,
                    networkCard(networkNow, paused),
                    if (paused) runsOnLine(choice) else text.rulesLine,
                    toggle = { if (text.stops || paused) model.disconnect() else model.connect() },
                    pick = model::select,
                    openHubs = model::openHubs,
                    openExit = openExit,
                    openAddress = openAddress,
                    openNetwork = { model.open(Screen.Network) },
                    editRules = { model.openTab(Tab.RULES) },
                )
            }
            Tab.PEERS -> {
                val devices by holder.network.devices.collectAsStateWithLifecycle()
                val query by holder.network.query.collectAsStateWithLifecycle()
                PeersTab(
                    devices,
                    status,
                    query,
                    search = holder.network::search,
                    openHubs = model::openHubs,
                    open = { model.open(Screen.Peer(Devices.keys(it))) },
                    retry = holder.network::refreshDevices,
                    names = names,
                    instead = LocalNetwork.inPlaceOfPeers(status.hubs, localNetwork.access)?.let { note ->
                        { LocalNetworkPage(note, localNetwork) }
                    },
                )
            }
            Tab.SERVICES -> {
                val services by holder.network.services.collectAsStateWithLifecycle()
                val peers by holder.network.peers.collectAsStateWithLifecycle()
                val local by holder.network.local.collectAsStateWithLifecycle()
                ServicesTab(
                    Devices.services(services, status),
                    (peers as? Loaded.Ready)?.value.orEmpty(),
                    local,
                    hub,
                    changeHub = model::openHubs,
                    setLevel = holder.network::setLevel,
                    setHubOnly = holder.network::setHubOnly,
                    addService = { model.open(Screen.AddService) },
                    removeLocal = holder.network::removeLocal,
                    announce = holder.network::setAnnounced,
                    retry = holder.network::refreshServices,
                    instead = LocalNetwork.inPlaceOfServices(status.hubs, localNetwork.access)?.let { note ->
                        { LocalNetworkPage(note, localNetwork) }
                    },
                )
            }
            Tab.RULES -> {
                val rules by holder.rules.rules.collectAsStateWithLifecycle()
                val filter by holder.rules.filter.collectAsStateWithLifecycle()
                val mode by holder.rules.mode.collectAsStateWithLifecycle()
                val pending by holder.rules.pendingMode.collectAsStateWithLifecycle()
                val labels = RulesModel.apps(rules).associate { rule -> rule.value to (holder.catalog.label(rule.value) ?: rule.value) }
                RulesTab(
                    rules,
                    status.hubs,
                    filter,
                    mode,
                    labels,
                    icons = holder.catalog::icon,
                    show = holder.rules::show,
                    actions = RuleActions(holder.rules::openForm, holder.rules::move, holder.rules::remove),
                    pickMode = holder.rules::pickMode,
                    chooseApps = openPicker,
                    add = addRule,
                    importFile = importRules,
                )
                pending?.let { next ->
                    ModeSwitchDialog(next, RulesModel.apps(rules).size, holder.rules::confirmMode, holder.rules::cancelMode)
                }
            }
        }
    }
}

private fun locationGranted(context: Context) =
    context.checkSelfPermission(Manifest.permission.ACCESS_FINE_LOCATION) == PackageManager.PERMISSION_GRANTED

/** The Diagnostics table (the canvas's More board). */
private fun diagnostics(
    context: Context,
    status: Status?,
    network: tech.mehran.groupn.vpn.NetworkNow,
    alwaysOn: tech.mehran.groupn.ui.AlwaysOn?,
): List<Detail> {
    val now = System.currentTimeMillis() / 1000
    val tunnel = status?.tunnel
    val handshake = tunnel?.latestHandshake?.let { Strings.handshakeAgo((now - it).coerceAtLeast(0)) } ?: Strings.NONE_YET
    val exit = status?.selection?.let { "${StatusText.exitName(it.exit)} · Vision" } ?: Strings.UNKNOWN
    val localNetwork = when {
        Build.VERSION.SDK_INT < LocalNetworkPermission.SDK -> Strings.NOT_NEEDED
        LocalNetworkPermission.isHeld(context) -> Strings.ALLOWED
        else -> Strings.NOT_ALLOWED
    }
    val version = runCatching { context.packageManager.getPackageInfo(context.packageName, 0).versionName }.getOrNull()
    return listOf(
        Detail(Strings.WG_HANDSHAKE, handshake),
        Detail(Strings.EXIT, exit),
        Detail(Strings.TUN, status?.address ?: Strings.UNKNOWN, mono = true),
        Detail(Strings.MTU, "4064", mono = true),
        Detail(Strings.UNDERLYING_NETWORK, networkName(network)),
        Detail(Strings.LOCAL_NETWORK_ACCESS, localNetwork),
        Detail(Strings.ALWAYS_ON, alwaysOn?.let { Strings.alwaysOnState(it.alwaysOn, it.lockdown) } ?: Strings.UNKNOWN),
        Detail(Strings.SENT_RECEIVED, tunnel?.let { "${megabytes(it.sentBytes)} / ${megabytes(it.receivedBytes)}" } ?: Strings.UNKNOWN),
        Detail(Strings.APP_VERSION, version ?: Strings.UNKNOWN),
    )
}

private fun megabytes(bytes: ULong): String = "${bytes.toLong() / 1_000_000} MB"

/** Writes the core's redacted report to the app's cache and returns a URI to share it by. */
private fun diagnosticsFile(context: Context): Uri {
    val version = runCatching { context.packageManager.getPackageInfo(context.packageName, 0).versionName }.getOrNull()
    val report = CoreRuntime.diagnostics("GrouPN for Android ${version ?: ""} on Android ${Build.VERSION.RELEASE}".trim())
    val folder = File(context.cacheDir, DIAGNOSTICS_FOLDER).also { it.mkdirs() }
    folder.listFiles()?.forEach { it.delete() }
    val file = File(folder, report.fileName).also { it.writeText(report.text) }
    return FileProvider.getUriForFile(context, "${context.packageName}.files", file)
}

private fun shareIntent(uri: Uri): Intent = Intent(Intent.ACTION_SEND)
    .setType("text/plain")
    .putExtra(Intent.EXTRA_STREAM, uri)
    .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)

/** A picked file's bytes; null for one larger than `limit` or unreadable. */
private fun readFile(context: Context, uri: Uri, limit: Int): ByteArray? = runCatching {
    context.contentResolver.openInputStream(uri)?.use { input ->
        val bytes = java.io.ByteArrayOutputStream()
        val chunk = ByteArray(8 * 1024)
        while (bytes.size() <= limit) {
            val read = input.read(chunk)
            if (read < 0) break
            bytes.write(chunk, 0, read)
        }
        bytes.toByteArray().takeIf { it.size <= limit }
    }
}.getOrNull()
