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
import tech.mehran.groupn.ui.HubState
import tech.mehran.groupn.ui.Hubs
import tech.mehran.groupn.ui.StatusText
import uniffi.mobile_core.RouteState
import uniffi.mobile_core.Status

/** The running notification's words; its button turns GrouPN off when `stops`, else on. */
data class RunningLook(val title: String, val body: String, val button: String?, val stops: Boolean)

/** The VPN's ongoing notification and the down and back alerts (the canvas's More board). */
object Notifications {
    const val RUNNING_ID = 1
    private const val ALERT_ID = 2
    private const val HUB_ALERT_ID = 3
    private const val CHANNEL_VPN = "vpn"
    private const val CHANNEL_ALERTS = "alerts-silent"

    /** The alerts' channel up to 0.3.4. Android lets no app silence a channel the user has changed. */
    private const val CHANNEL_LOUD_ALERTS = "alerts"

    private val clock = DateTimeFormatter.ofPattern("HH:mm")

    fun clockTime(seconds: Long): String =
        clock.format(Instant.ofEpochSecond(seconds).atZone(ZoneId.systemDefault()))

    fun createChannels(context: Context) {
        val manager = context.getSystemService(NotificationManager::class.java)
        manager.createNotificationChannel(
            NotificationChannel(CHANNEL_VPN, Strings.CHANNEL_VPN, NotificationManager.IMPORTANCE_LOW)
                .apply { description = Strings.CHANNEL_VPN_BODY },
        )
        val loud = manager.getNotificationChannel(CHANNEL_LOUD_ALERTS)
        manager.createNotificationChannel(
            NotificationChannel(CHANNEL_ALERTS, Strings.CHANNEL_ALERTS, alertsImportance(loud?.importance))
                .apply { description = Strings.CHANNEL_ALERTS_BODY },
        )
        if (loud != null) manager.deleteNotificationChannel(CHANNEL_LOUD_ALERTS)
    }

    /**
     * How the alerts' channel starts: with no sound and no vibration, and no louder than the user
     * had the one it replaces, whose importance `before` was; off stays off.
     */
    fun alertsImportance(before: Int?): Int =
        minOf(before ?: NotificationManager.IMPORTANCE_LOW, NotificationManager.IMPORTANCE_LOW)

    /**
     * What the service's notification says: the hero's title and first route, and its one action;
     * with several hubs, the selected one and then the others; while paused on a network not
     * chosen, that it waits for one.
     */
    fun look(status: Status?, paused: Boolean): RunningLook {
        val text = status?.let { StatusText.of(it, ::clockTime) } ?: return RunningLook(Strings.STARTING, "", null, stops = false)
        if (paused) return RunningLook(Strings.PAUSED_TITLE, Strings.PAUSED_BODY, Strings.TURN_OFF, stops = true)
        val first = text.routes.firstOrNull()?.label.orEmpty()
        val hub = Hubs.selectedName(status) ?: return RunningLook(text.title, first, text.button, text.stops)
        return when (text.kind) {
            HeroKind.CONNECTED -> {
                val profile = status.selection?.let { StatusText.profileName(it.profile) }.orEmpty()
                RunningLook(Strings.notificationConnectedTo(hub, profile), usedFor(status, hub) ?: first, Strings.disconnectHub(hub), stops = true)
            }
            HeroKind.OFF, HeroKind.OFF_RULES -> RunningLook(text.title, text.subtitle, Strings.connectHub(hub), stops = false)
            HeroKind.CONNECTING -> RunningLook(text.title, first, Strings.cancelHub(hub), stops = true)
            HeroKind.DOWN -> RunningLook(text.title, first, Strings.disconnectHub(hub), stops = true)
        }
    }

    /** "LAN on home and office, internet through REALITY"; null when neither is so. */
    private fun usedFor(status: Status, hub: String): String? {
        val others = Hubs.others(status, HubState.CONNECTED)
        val lans = if (status.routes.lan == RouteState.THROUGH) listOf(hub) + others else others
        val exit = status.selection?.exit?.takeIf { status.routes.internet == RouteState.THROUGH }?.let(StatusText::exitName)
        val internet = exit?.let(Strings::internetThrough)
        return when {
            lans.isEmpty() -> internet
            internet == null -> Strings.lanOn(lans)
            else -> "${Strings.lanOn(lans)}, ${internet.replaceFirstChar(Char::lowercase)}"
        }
    }

    fun running(context: Context, status: Status?, paused: Boolean = false): Notification {
        val look = look(status, paused)
        val builder = Notification.Builder(context, CHANNEL_VPN)
            .setSmallIcon(R.drawable.ic_stat_groupn)
            .setContentTitle(look.title)
            .setContentText(look.body)
            .setStyle(Notification.BigTextStyle().bigText(look.body))
            .setContentIntent(openApp(context))
            .setOngoing(true)
            .setOnlyAlertOnce(true)
            .setCategory(Notification.CATEGORY_SERVICE)
        if (look.button != null) {
            val action = if (look.stops) GroupnVpnService.ACTION_DISCONNECT else GroupnVpnService.ACTION_CONNECT
            val intent = Intent(context, GroupnVpnService::class.java).setAction(action)
            val pending = PendingIntent.getService(context, 0, intent, PendingIntent.FLAG_IMMUTABLE)
            builder.addAction(Notification.Action.Builder(null, look.button, pending).build())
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
        context.getSystemService(NotificationManager::class.java).notify(ALERT_ID, alertOf(context, title, body))
    }

    fun dismissAlert(context: Context) = context.getSystemService(NotificationManager::class.java).cancel(ALERT_ID)

    /** A hub beside the selected one went down or came back; one alert per hub, which "is back" replaces. */
    fun hubAlert(context: Context, id: String, title: String, body: String) {
        if (!allowed(context)) return
        context.getSystemService(NotificationManager::class.java).notify(id, HUB_ALERT_ID, alertOf(context, title, body))
    }

    fun dismissHubAlert(context: Context, id: String) =
        context.getSystemService(NotificationManager::class.java).cancel(id, HUB_ALERT_ID)

    private fun alertOf(context: Context, title: String, body: String): Notification =
        Notification.Builder(context, CHANNEL_ALERTS)
            .setSmallIcon(R.drawable.ic_stat_groupn)
            .setContentTitle(title)
            .setContentText(body)
            .setStyle(Notification.BigTextStyle().bigText(body))
            .setContentIntent(openApp(context))
            .setAutoCancel(true)
            .build()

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
