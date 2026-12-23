package tech.mehran.groupn.vpn

import android.app.PendingIntent
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.net.VpnService
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.service.quicksettings.Tile
import android.service.quicksettings.TileService
import android.util.Log
import tech.mehran.groupn.MainActivity
import tech.mehran.groupn.Strings
import tech.mehran.groupn.core.CoreRuntime
import tech.mehran.groupn.ui.HeroKind
import tech.mehran.groupn.ui.HubState
import tech.mehran.groupn.ui.Hubs
import tech.mehran.groupn.ui.StatusText
import uniffi.mobile_core.Status

/** What the tile shows for a status (the canvas's tile states). */
data class TileLook(val state: Int, val subtitle: String, val opensApp: Boolean)

/**
 * The quick-settings tile: connect and disconnect the selected hub from the shade; with no bundle,
 * or before Android's VPN consent, it opens the app instead. A long press opens the Hubs page.
 */
class GroupnTileService : TileService() {
    private val main = Handler(Looper.getMainLooper())

    /** While the shade shows the tile, each status change redraws it. */
    private val following: (Status) -> Unit = { main.post(::show) }

    override fun onStartListening() {
        super.onStartListening()
        CoreRuntime.addListener(following)
        show()
    }

    override fun onStopListening() {
        CoreRuntime.removeListener(following)
        super.onStopListening()
    }

    override fun onClick() {
        super.onClick()
        val status = CoreRuntime.status.value ?: CoreRuntime.start(this).status()
        val look = look(status, GroupnVpnService.paused.value, needsConsent = VpnService.prepare(this) != null)
        if (look.opensApp) {
            openApp()
            return
        }
        val stops = look.state == Tile.STATE_ACTIVE
        val intent = if (stops) GroupnVpnService.disconnectIntent(this) else GroupnVpnService.connectIntent(this, null)
        try {
            startForegroundService(intent)
        } catch (error: IllegalStateException) {
            Log.w(TAG, "the tile could not start the VPN service: ${error.message}")
            openApp()
        }
    }

    private fun show() {
        val tile = qsTile ?: return
        val status = CoreRuntime.status.value
        val look = look(status, GroupnVpnService.paused.value, needsConsent = false)
        tile.label = Strings.APP
        tile.state = look.state
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) tile.subtitle = look.subtitle
        // A small tile shows no subtitle; a screen reader says it all the same.
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) tile.stateDescription = look.subtitle
        tile.updateTile()
    }

    private fun openApp() {
        val intent = Intent(this, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
            startActivityAndCollapse(PendingIntent.getActivity(this, 0, intent, PendingIntent.FLAG_IMMUTABLE))
        } else {
            @Suppress("DEPRECATION", "StartActivityAndCollapseDeprecated")
            startActivityAndCollapse(intent)
        }
    }

    companion object {
        private const val TAG = "GroupnTile"

        /** Asks Android to show the tile again after a change. */
        fun refresh(context: Context) {
            requestListeningState(context, ComponentName(context, GroupnTileService::class.java))
        }

        /** The tile for `status`: null before the core started, which counts as not set up. */
        fun look(status: Status?, paused: Boolean, needsConsent: Boolean): TileLook {
            val selection = status?.selection
                ?: return TileLook(Tile.STATE_UNAVAILABLE, Strings.TILE_NOT_SET_UP, opensApp = true)
            val text = StatusText.of(status, Notifications::clockTime)
            if (paused) return TileLook(Tile.STATE_ACTIVE, Strings.PAUSED_TITLE, opensApp = false)
            val hub = Hubs.selectedName(status)
            return when (text.kind) {
                HeroKind.CONNECTED -> {
                    val profile = StatusText.profileName(selection.profile)
                    TileLook(Tile.STATE_ACTIVE, if (hub == null) Strings.tileConnected(profile) else Strings.tileHub(hub, profile), false)
                }
                HeroKind.CONNECTING -> TileLook(Tile.STATE_ACTIVE, text.title, false)
                HeroKind.DOWN -> TileLook(Tile.STATE_ACTIVE, text.title, false)
                HeroKind.OFF, HeroKind.OFF_RULES ->
                    TileLook(Tile.STATE_INACTIVE, if (hub == null) text.title else offText(status, hub), opensApp = needsConsent)
            }
        }

        /** "home off · office on". */
        private fun offText(status: Status, hub: String): String {
            val on = Hubs.others(status, HubState.CONNECTED)
            return listOfNotNull(Strings.tileHubOff(hub), if (on.isEmpty()) null else Strings.tileHubsOn(on)).joinToString(" · ")
        }
    }
}
