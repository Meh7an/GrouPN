package tech.mehran.groupn.ui

import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.update
import tech.mehran.groupn.Strings
import tech.mehran.groupn.core.CoreGateway
import tech.mehran.groupn.core.HubsGateway
import uniffi.mobile_core.BundleKind
import uniffi.mobile_core.BundlePreview
import uniffi.mobile_core.ExitRoute
import uniffi.mobile_core.HubPreview
import uniffi.mobile_core.Profile
import uniffi.mobile_core.Selection

/** The screen in front. */
sealed interface Screen {
    data object Scan : Screen

    data class Review(val preview: BundlePreview, val bundle: ByteArray, val profile: Profile) : Screen {
        override fun equals(other: Any?): Boolean =
            other is Review && other.preview == preview && other.profile == profile && other.bundle.contentEquals(bundle)

        override fun hashCode(): Int = preview.hashCode() * 31 + profile.hashCode()
    }

    /** The bundle's hub before it is added beside the others, or replaced; see [HubReview]. */
    data class AddHub(val review: HubReview) : Screen

    /** The hubs of this phone. */
    data object Hubs : Screen

    /** A bundle this app cannot import: not a bundle (`preview` null), or made for another device. */
    data class WrongBundle(val preview: BundlePreview?) : Screen

    data object VpnPermission : Screen

    data object VpnRefused : Screen

    /** The four tabs; which one is [AppModel.tab]. */
    data object Status : Screen

    data object Settings : Screen

    /** A peer by its place on each hub that lists it, so the page stays on it as they come and go. */
    data class Peer(val keys: List<DeviceKey>) : Screen

    data object AddService : Screen

    data object AppPicker : Screen

    data object Network : Screen

    data object Diagnostics : Screen

    data object Licenses : Screen
}

/** A bundle read on a phone that has a hub already, waiting for the user's word. */
class HubReview(
    val preview: BundlePreview,
    val bundle: ByteArray,
    val hub: HubPreview,
    /** The hub's name on this phone, as typed. */
    val name: String,
    /** This phone's address at the hub the bundle replaces; null when it adds one. */
    val addressNow: String?,
    val importing: Boolean = false,
    val error: String? = null,
) {
    val replaces: Boolean get() = hub.replaces

    /** What is wrong with the name; a replaced hub keeps the one it has. */
    val nameError: String? get() = if (replaces) null else Hubs.nameProblem(name)

    fun with(name: String = this.name, importing: Boolean = false, error: String? = null) =
        HubReview(preview, bundle, hub, name, addressNow, importing, error)
}

/** Another app holds Android's always-on VPN; `name` when GrouPN can tell which. */
data class AnotherVpn(val name: String?)

/** A sheet over the screen, each asked once at its moment (the canvas's permission order). */
enum class Sheet { LOCAL_NETWORK, NOTIFICATIONS }

/** What the activity must do for the model: Android's own dialogs and the service. */
sealed interface Request {
    data object LocalNetwork : Request

    data object Vpn : Request

    data object Notifications : Request

    data class StartVpn(val selection: Selection?) : Request

    /** Turn on the hub of this id, now that Android lets the VPN run. */
    data class ConnectHub(val id: String) : Request

    data object StopVpn : Request
}

/** The phone's permissions as the model needs them; the activity answers from Android. */
interface Permissions {
    /** Android 17 and later: the app's sockets to local networks need ACCESS_LOCAL_NETWORK. */
    fun needsLocalNetwork(): Boolean

    /** Whether VpnService.prepare still has to ask. */
    fun needsVpnConsent(): Boolean

    /** Android 13 and later, not granted and not asked before. */
    fun shouldAskNotifications(): Boolean

    /** After a refused consent: another app's VPN is up, so it is likely always-on. */
    fun anotherVpn(): AnotherVpn?
}

/** The first run, the permissions and the Status screen, as one state machine (M4.2). */
class AppModel(
    private val core: CoreGateway,
    private val hubs: HubsGateway,
    private val permissions: Permissions,
    private val background: Background = { it() },
) {
    private val screenFlow = MutableStateFlow<Screen>(Screen.Status)
    val screen: StateFlow<Screen> = screenFlow

    private val sheetFlow = MutableStateFlow<Sheet?>(null)
    val sheet: StateFlow<Sheet?> = sheetFlow

    private val requestFlow = MutableStateFlow<Request?>(null)
    val request: StateFlow<Request?> = requestFlow

    private val errorFlow = MutableStateFlow<String?>(null)
    val error: StateFlow<String?> = errorFlow

    private val tabFlow = MutableStateFlow(Tab.STATUS)
    val tab: StateFlow<Tab> = tabFlow

    private val anotherVpnFlow = MutableStateFlow<AnotherVpn?>(null)
    val anotherVpn: StateFlow<AnotherVpn?> = anotherVpnFlow

    /** What starts once the permissions are settled, and the screen it leaves in front. */
    private var starting: Request = Request.StartVpn(null)
    private var startsOn: Screen = Screen.Status
    private var firstRun = false

    /** An import opens from Status's menu or from Hubs, and goes back there. */
    private var importFrom: Screen = Screen.Status

    /** Opens Status when a bundle is imported, the first run otherwise. */
    fun open() {
        screenFlow.value = if (core.status.value?.selection == null) Screen.Scan else Screen.Status
    }

    fun openImport() {
        errorFlow.value = null
        importFrom = if (screenFlow.value == Screen.Hubs) Screen.Hubs else Screen.Status
        screenFlow.value = Screen.Scan
    }

    /** Scan again, for a bundle this app cannot import. */
    fun scanAgain() {
        screenFlow.value = Screen.Scan
    }

    /** The Hubs page, once there is a hub to show; an import on its way opens it by itself. */
    fun openHubs() {
        if (!hasBundle()) return
        screenFlow.update { screen -> if (screen is Screen.AddHub && screen.review.importing) screen else Screen.Hubs }
    }

    /** What the way back from an import says it returns to. */
    val importBackLabel: String get() = if (importFrom == Screen.Hubs) Strings.BACK_TO_HUBS else Strings.BACK

    private fun hasBundle(): Boolean = core.status.value?.selection != null

    fun openSettings() {
        screenFlow.value = Screen.Settings
    }

    /** Network opens from Status's card or from Settings, and goes back there. */
    private var networkFrom: Screen = Screen.Status

    fun open(screen: Screen) {
        if (screen == Screen.Network) networkFrom = screenFlow.value
        screenFlow.value = screen
    }

    fun openTab(tab: Tab) {
        tabFlow.value = tab
        screenFlow.value = Screen.Status
    }

    /** Back from a screen; false when the activity should close. */
    fun back(): Boolean {
        val hasBundle = hasBundle()
        screenFlow.value = when (val shown = screenFlow.value) {
            is Screen.Review, is Screen.WrongBundle -> Screen.Scan
            is Screen.AddHub -> if (shown.review.importing) shown else importFrom
            Screen.Hubs, Screen.Settings, Screen.Diagnostics -> Screen.Status
            Screen.Licenses -> Screen.Settings
            Screen.Network -> networkFrom
            is Screen.Peer, Screen.AddService, Screen.AppPicker -> Screen.Status
            Screen.Scan -> if (hasBundle) importFrom else return false
            Screen.VpnPermission, Screen.VpnRefused -> if (hasBundle) startsOn else return false
            Screen.Status -> {
                if (tabFlow.value == Tab.STATUS) return false
                tabFlow.value = Tab.STATUS
                Screen.Status
            }
        }
        return true
    }

    /** A scanned code's text or an opened file's bytes. */
    fun read(bundle: ByteArray) {
        errorFlow.value = null
        val preview = try {
            core.preview(bundle)
        } catch (error: Exception) {
            screenFlow.value = Screen.WrongBundle(null)
            return
        }
        when {
            preview.kind != BundleKind.GROUPN_PHONE -> screenFlow.value = Screen.WrongBundle(preview)
            hasBundle() -> reviewHub(preview, bundle)
            else -> screenFlow.value = Screen.Review(preview, bundle, Profile.FULL)
        }
    }

    /** Shows what a bundle would add or replace; nothing is imported before the user's word. */
    private fun reviewHub(preview: BundlePreview, bundle: ByteArray) = background {
        val next = try {
            val hub = hubs.previewHub(bundle)
            val now = core.status.value?.hubs.orEmpty().firstOrNull { it.id == hub.id }
            Screen.AddHub(HubReview(preview, bundle, hub, hub.name, now?.address))
        } catch (error: Exception) {
            Screen.WrongBundle(null)
        }
        // The camera may read the same code twice before the first review shows.
        screenFlow.update { screen -> if (screen is Screen.AddHub) screen else next }
    }

    fun nameHub(name: String) = updateReview { it.with(name = name) }

    private fun updateReview(change: (HubReview) -> HubReview) =
        screenFlow.update { screen -> if (screen is Screen.AddHub) Screen.AddHub(change(screen.review)) else screen }

    /** Add and connect, Add only, or Replace; a replaced hub that ran connects again by itself. */
    fun importHub(connects: Boolean) {
        val review = (screenFlow.value as? Screen.AddHub)?.review ?: return
        if (review.importing || review.nameError != null) return
        val selection = Selection(Profile.FULL, review.preview.exits.firstOrNull() ?: ExitRoute.REALITY)
        updateReview { it.with(importing = true) }
        background {
            try {
                val imported = hubs.importHub(review.bundle, selection, if (review.replaces) null else review.name.trim())
                screenFlow.value = if (review.replaces) importFrom else Screen.Hubs
                if (connects) connectHub(imported.id)
            } catch (error: Exception) {
                updateReview { it.with(error = Strings.importFailed(failure(error).message)) }
            }
        }
    }

    fun pickProfile(profile: Profile) {
        screenFlow.update { screen -> if (screen is Screen.Review) screen.copy(profile = profile) else screen }
    }

    /** Review's Import and connect. */
    fun importAndConnect() {
        val review = screenFlow.value as? Screen.Review ?: return
        val exit = review.preview.exits.firstOrNull() ?: ExitRoute.REALITY
        val selection = Selection(review.profile, exit)
        try {
            hubs.importHub(review.bundle, selection, null)
        } catch (error: Exception) {
            errorFlow.value = Strings.importFailed(error.message.orEmpty())
            return
        }
        firstRun = true
        connect(selection)
    }

    /** The hero's Connect, or the first run's after import. */
    fun connect(selection: Selection? = null) = startAfterPermissions(Request.StartVpn(selection), Screen.Status)

    /** Connect on a hub's row, or after it was added; Hubs stays in front. */
    fun connectHub(id: String) = startAfterPermissions(Request.ConnectHub(id), Screen.Hubs)

    private fun startAfterPermissions(request: Request, screen: Screen) {
        starting = request
        startsOn = screen
        if (permissions.needsLocalNetwork()) {
            sheetFlow.value = Sheet.LOCAL_NETWORK
            return
        }
        askVpn()
    }

    /** The local-network sheet's Continue; Android's dialog comes next. */
    fun continueLocalNetwork() {
        sheetFlow.value = null
        requestFlow.value = Request.LocalNetwork
    }

    /** The sheet's Connect without it, or Android's answer to the permission. */
    fun localNetworkDone() {
        sheetFlow.value = null
        requestFlow.value = null
        askVpn()
    }

    private fun askVpn() {
        if (!permissions.needsVpnConsent()) {
            start()
            return
        }
        if (firstRun) {
            screenFlow.value = Screen.VpnPermission
        } else {
            requestFlow.value = Request.Vpn
        }
    }

    /** The VPN permission screen's Set up the VPN, or Try again after a refusal. */
    fun askVpnNow() {
        requestFlow.value = Request.Vpn
    }

    fun vpnAnswered(allowed: Boolean) {
        requestFlow.value = null
        if (allowed) {
            start()
            return
        }
        val another = permissions.anotherVpn()
        if (another != null) {
            anotherVpnFlow.value = another
            screenFlow.value = startsOn
        } else {
            screenFlow.value = Screen.VpnRefused
        }
    }

    fun dismissAnotherVpn() {
        anotherVpnFlow.value = null
    }

    private fun start() {
        requestFlow.value = starting
        screenFlow.value = startsOn
        if (permissions.shouldAskNotifications()) {
            sheetFlow.value = Sheet.NOTIFICATIONS
        }
        firstRun = false
    }

    /** The activity started or stopped the service. */
    fun requestDone() {
        requestFlow.value = null
    }

    fun allowNotifications() {
        sheetFlow.value = null
        requestFlow.value = Request.Notifications
    }

    fun dismissSheet() {
        sheetFlow.value = null
    }

    fun disconnect() {
        requestFlow.value = Request.StopVpn
    }

    /** The Status screen's profile buttons: in place while connected, for the next connect when off. */
    fun select(profile: Profile) {
        val current = core.status.value?.selection ?: return
        if (current.profile == profile) return
        change(Selection(profile, current.exit))
    }

    /** The exit route sheet: in place while connected, for the next connect when off. */
    fun selectExit(exit: ExitRoute) {
        val current = core.status.value?.selection ?: return
        if (current.exit == exit) return
        change(Selection(current.profile, exit))
    }

    /** A change of selection reconnects, which may wait on the exit: never on the main thread. */
    private fun change(selection: Selection) = background {
        try {
            errorFlow.value = null
            core.select(selection)
        } catch (error: Exception) {
            errorFlow.value = Strings.connectFailed(error.message.orEmpty())
        }
    }

    fun dismissError() {
        errorFlow.value = null
    }
}
