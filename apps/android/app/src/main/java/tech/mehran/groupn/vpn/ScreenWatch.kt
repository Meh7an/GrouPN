package tech.mehran.groupn.vpn

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.os.PowerManager

/** Whether the screen is on, now and at each change. Android tells only a receiver a running app registered. */
class ScreenWatch(private val context: Context, private val changed: (Boolean) -> Unit) {
    private val receiver = object : BroadcastReceiver() {
        override fun onReceive(context: Context, intent: Intent) = changed(intent.action == Intent.ACTION_SCREEN_ON)
    }

    fun start() {
        val filter = IntentFilter(Intent.ACTION_SCREEN_ON).apply { addAction(Intent.ACTION_SCREEN_OFF) }
        context.registerReceiver(receiver, filter)
        changed(context.getSystemService(PowerManager::class.java).isInteractive)
    }

    fun stop() {
        runCatching { context.unregisterReceiver(receiver) }
    }
}
