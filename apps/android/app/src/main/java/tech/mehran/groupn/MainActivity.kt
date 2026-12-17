package tech.mehran.groupn

import android.Manifest
import android.app.Application
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.net.VpnService
import android.os.Build
import android.os.Bundle
import android.provider.Settings
import androidx.activity.ComponentActivity
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.foundation.layout.fillMaxSize
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.viewmodel.compose.viewModel
import tech.mehran.groupn.core.CoreRuntime
import tech.mehran.groupn.ui.AppModel
import tech.mehran.groupn.ui.PermissionSheet
import tech.mehran.groupn.ui.Permissions
import tech.mehran.groupn.ui.Request
import tech.mehran.groupn.ui.ReviewScreen
import tech.mehran.groupn.ui.ScanScreen
import tech.mehran.groupn.ui.Screen
import tech.mehran.groupn.ui.SettingsScreen
import tech.mehran.groupn.ui.Sheet
import tech.mehran.groupn.ui.StatusScreen
import tech.mehran.groupn.ui.StatusText
import tech.mehran.groupn.ui.VpnPermissionScreen
import tech.mehran.groupn.ui.VpnRefusedScreen
import tech.mehran.groupn.ui.WrongBundleScreen
import tech.mehran.groupn.ui.theme.GroupnTheme
import tech.mehran.groupn.vpn.GroupnVpnService
import tech.mehran.groupn.vpn.Notifications

class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        setContent {
            GroupnTheme {
                Surface(Modifier.fillMaxSize(), color = MaterialTheme.colorScheme.background) {
                    val holder: ModelHolder = viewModel()
                    GroupnApp(holder.model, close = ::finish)
                }
            }
        }
    }
}

/** Keeps the model and the started core across configuration changes. */
class ModelHolder(application: Application) : AndroidViewModel(application) {
    val model: AppModel

    init {
        CoreRuntime.start(application)
        model = AppModel(CoreRuntime, AndroidPermissions(application))
        model.open()
    }
}

/** The permissions as Android reports them; the sheets are asked once each. */
class AndroidPermissions(private val context: Context) : Permissions {
    private val asked = context.getSharedPreferences("asked", Context.MODE_PRIVATE)

    override fun needsLocalNetwork(): Boolean {
        if (Build.VERSION.SDK_INT < LOCAL_NETWORK_SDK || granted(LOCAL_NETWORK)) return false
        return once(KEY_LOCAL_NETWORK)
    }

    override fun needsVpnConsent(): Boolean = VpnService.prepare(context) != null

    override fun shouldAskNotifications(): Boolean {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU) return false
        if (granted(Manifest.permission.POST_NOTIFICATIONS)) return false
        return once(KEY_NOTIFICATIONS)
    }

    private fun granted(permission: String) =
        context.checkSelfPermission(permission) == PackageManager.PERMISSION_GRANTED

    private fun once(key: String): Boolean {
        if (asked.getBoolean(key, false)) return false
        asked.edit().putBoolean(key, true).apply()
        return true
    }

    companion object {
        /** Android 17's runtime permission for the app's own sockets to local networks. */
        const val LOCAL_NETWORK = "android.permission.ACCESS_LOCAL_NETWORK"
        const val LOCAL_NETWORK_SDK = 37
        private const val KEY_LOCAL_NETWORK = "local_network"
        private const val KEY_NOTIFICATIONS = "notifications"
    }
}

private const val MAX_BUNDLE_BYTES = 64 * 1024

@Composable
private fun GroupnApp(model: AppModel, close: () -> Unit) {
    val context = androidx.compose.ui.platform.LocalContext.current
    val screen by model.screen.collectAsStateWithLifecycle()
    val sheet by model.sheet.collectAsStateWithLifecycle()
    val request by model.request.collectAsStateWithLifecycle()
    val error by model.error.collectAsStateWithLifecycle()
    val status by CoreRuntime.status.collectAsStateWithLifecycle()
    val alwaysOn by GroupnVpnService.alwaysOn.collectAsStateWithLifecycle()
    var cameraAllowed by remember {
        mutableStateOf(context.checkSelfPermission(Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED)
    }

    val camera = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { cameraAllowed = it }
    val localNetwork = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) {
        model.localNetworkDone()
    }
    val notifications = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) {
        model.requestDone()
    }
    val vpn = rememberLauncherForActivityResult(ActivityResultContracts.StartActivityForResult()) { result ->
        model.vpnAnswered(result.resultCode == android.app.Activity.RESULT_OK)
    }
    val file = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        uri?.let { readBundle(context, it) }?.let(model::read)
    }
    val openFile = { file.launch(arrayOf("*/*")) }
    val openVpnSettings = { context.startActivity(Intent(Settings.ACTION_VPN_SETTINGS)) }

    BackHandler { if (!model.back()) close() }

    LaunchedEffect(request) {
        when (val now = request) {
            Request.LocalNetwork -> localNetwork.launch(AndroidPermissions.LOCAL_NETWORK)
            Request.Vpn -> {
                val consent = VpnService.prepare(context)
                if (consent == null) model.vpnAnswered(true) else vpn.launch(consent)
            }
            Request.Notifications -> notifications.launch(Manifest.permission.POST_NOTIFICATIONS)
            is Request.StartVpn -> {
                context.startForegroundService(GroupnVpnService.connectIntent(context, now.selection))
                model.requestDone()
            }
            Request.StopVpn -> {
                context.startForegroundService(GroupnVpnService.disconnectIntent(context))
                model.requestDone()
            }
            null -> Unit
        }
    }

    when (val shown = screen) {
        Screen.Scan -> ScanScreen(
            cameraAllowed = cameraAllowed,
            askCamera = { camera.launch(Manifest.permission.CAMERA) },
            openFile = openFile,
            scanned = model::read,
        )
        is Screen.Review -> ReviewScreen(
            shown.preview,
            shown.profile,
            error,
            back = { model.back() },
            pick = model::pickProfile,
            import = model::importAndConnect,
        )
        is Screen.WrongBundle -> WrongBundleScreen(shown.preview, scanAgain = model::openImport, openFile = openFile)
        Screen.VpnPermission -> VpnPermissionScreen(model::askVpnNow)
        Screen.VpnRefused -> VpnRefusedScreen(model::askVpnNow, openVpnSettings)
        Screen.Settings -> SettingsScreen(alwaysOn, back = { model.back() }, openVpnSettings = openVpnSettings)
        Screen.Status -> status?.let { now ->
            val text = StatusText.of(now, Notifications::clockTime)
            StatusScreen(
                now,
                text,
                error,
                toggle = { if (text.stops) model.disconnect() else model.connect() },
                pick = model::select,
                openImport = model::openImport,
                openSettings = model::openSettings,
            )
        }
    }

    sheet?.let { shown ->
        when (shown) {
            Sheet.LOCAL_NETWORK -> PermissionSheet(shown, model::continueLocalNetwork, model::localNetworkDone)
            Sheet.NOTIFICATIONS -> PermissionSheet(shown, model::allowNotifications, model::dismissSheet)
        }
    }
}

/** A bundle file's bytes; null for one too large to be a bundle or unreadable. */
private fun readBundle(context: Context, uri: Uri): ByteArray? = runCatching {
    context.contentResolver.openInputStream(uri)?.use { input ->
        val bytes = java.io.ByteArrayOutputStream()
        val chunk = ByteArray(8 * 1024)
        while (bytes.size() <= MAX_BUNDLE_BYTES) {
            val read = input.read(chunk)
            if (read < 0) break
            bytes.write(chunk, 0, read)
        }
        bytes.toByteArray().takeIf { it.size <= MAX_BUNDLE_BYTES }
    }
}.getOrNull()
