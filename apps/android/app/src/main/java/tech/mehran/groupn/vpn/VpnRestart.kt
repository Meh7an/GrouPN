package tech.mehran.groupn.vpn

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.net.VpnService
import android.util.Log
import kotlin.concurrent.thread
import tech.mehran.groupn.core.CoreRuntime
import tech.mehran.groupn.update.AppUpdates

/** Starts the VPN service again as the user left it, when the process runs without it. */
object VpnRestart {
    /** Needs the started core. Does nothing while Android's VPN consent is missing. */
    fun run(context: Context) {
        if (CoreRuntime.vpnAttached) return
        val restart = HubRun.restart(
            AppSettings.of(context).wanted,
            CoreRuntime.hubsLeftOn().others,
            HubRun.narrow(CoreRuntime.now()),
        )
        val intent = when (restart) {
            Restart.HUBS -> GroupnVpnService.connectOthersIntent(context)
            Restart.NARROW -> GroupnVpnService.keepIntent(context)
            Restart.NONE -> return
        }
        if (VpnService.prepare(context) == null) context.startForegroundService(intent)
    }
}

/** An installed update ends the process and the VPN with it; this brings the VPN back. */
class UpdateReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        if (intent.action != Intent.ACTION_MY_PACKAGE_REPLACED) return
        AppUpdates.start(context)
        val pending = goAsync()
        thread(name = "groupn-updated") {
            runCatching {
                CoreRuntime.start(context)
                VpnRestart.run(context)
            }.onFailure { Log.w(TAG, "the VPN did not come back after the update: ${it.message}") }
            pending.finish()
        }
    }

    private companion object {
        const val TAG = "GroupnVpn"
    }
}
