package tech.mehran.groupn.vpn

import android.Manifest
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Build
import java.time.Instant
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import tech.mehran.groupn.MainActivity
import tech.mehran.groupn.R
import tech.mehran.groupn.Strings
import tech.mehran.groupn.ui.HeroKind
import tech.mehran.groupn.ui.StatusText
import uniffi.mobile_core.Status

/** The VPN's ongoing notification and the down and back alerts (the canvas's More board). */
object Notifications {
    const val RUNNING_ID = 1
    private const val ALERT_ID = 2
    private const val CHANNEL_VPN = "vpn"
    private const val CHANNEL_ALERTS = "alerts"

    private val clock = DateTimeFormatter.ofPattern("HH:mm")

    fun clockTime(seconds: Long): String =
        clock.format(Instant.ofEpochSecond(seconds).atZone(ZoneId.systemDefault()))

    fun createChannels(context: Context) {
        val manager = context.getSystemService(NotificationManager::class.java)
        manager.createNotificationChannel(
            NotificationChannel(CHANNEL_VPN, Strings.CHANNEL_VPN, NotificationManager.IMPORTANCE_LOW)
                .apply { description = Strings.CHANNEL_VPN_BODY },
        )
        manager.createNotificationChannel(
            NotificationChannel(CHANNEL_ALERTS, Strings.CHANNEL_ALERTS, NotificationManager.IMPORTANCE_DEFAULT)
                .apply { description = Strings.CHANNEL_ALERTS_BODY },
        )
    }

    /**
     * The service's notification: the hero's title and first route, and its one action; while
     * paused on a network not chosen, that it waits for one.
     */
    fun running(context: Context, status: Status?, paused: Boolean = false): Notification {
        val text = status?.let { StatusText.of(it, ::clockTime) }
        val title = if (paused) Strings.PAUSED_TITLE else text?.title ?: Strings.STARTING
        val body = if (paused) Strings.PAUSED_BODY else text?.routes?.firstOrNull()?.label.orEmpty()
        val builder = Notification.Builder(context, CHANNEL_VPN)
            .setSmallIcon(R.drawable.ic_stat_groupn)
            .setContentTitle(title)
            .setContentText(body)
            .setContentIntent(openApp(context))
            .setOngoing(true)
            .setOnlyAlertOnce(true)
            .setCategory(Notification.CATEGORY_SERVICE)
        if (text != null) {
            val stops = text.stops || paused
            val action = if (stops) GroupnVpnService.ACTION_DISCONNECT else GroupnVpnService.ACTION_CONNECT
            val intent = Intent(context, GroupnVpnService::class.java).setAction(action)
            val pending = PendingIntent.getService(context, 0, intent, PendingIntent.FLAG_IMMUTABLE)
            val label = if (paused) Strings.TURN_OFF else text.button
            builder.addAction(Notification.Action.Builder(null, label, pending).build())
        }
        return builder.build()
    }

    fun update(context: Context, status: Status?, paused: Boolean) {
        if (!allowed(context)) return
        context.getSystemService(NotificationManager::class.java)
            .notify(RUNNING_ID, running(context, status, paused))
    }

    /** Down after it was up, or back after it was down. */
    fun alert(context: Context, before: HeroKind?, now: HeroKind) {
        if (!allowed(context)) return
        val (title, body) = when {
            now == HeroKind.DOWN && before != HeroKind.DOWN -> Strings.VPN_DOWN to Strings.ALERT_DOWN_BODY
            now == HeroKind.CONNECTED && before == HeroKind.DOWN -> Strings.ALERT_BACK to Strings.ALERT_BACK_BODY
            else -> return
        }
        val alert = Notification.Builder(context, CHANNEL_ALERTS)
            .setSmallIcon(R.drawable.ic_stat_groupn)
            .setContentTitle(title)
            .setContentText(body)
            .setContentIntent(openApp(context))
            .setAutoCancel(true)
            .build()
        context.getSystemService(NotificationManager::class.java).notify(ALERT_ID, alert)
    }

    private fun allowed(context: Context): Boolean =
        Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU ||
            context.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) == PackageManager.PERMISSION_GRANTED

    private fun openApp(context: Context): PendingIntent = PendingIntent.getActivity(
        context,
        0,
        Intent(context, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP),
        PendingIntent.FLAG_IMMUTABLE,
    )
}
