package tech.mehran.groupn.update

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.job.JobInfo
import android.app.job.JobScheduler
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.pm.PackageInfo
import android.content.pm.PackageInstaller
import android.content.pm.PackageManager
import android.os.Build
import android.os.PowerManager
import android.util.Log
import java.io.File
import java.security.MessageDigest
import java.util.concurrent.TimeUnit
import tech.mehran.groupn.R

/** The updater's Android: the installer, the jobs and the notifications. */
class AndroidPhone(private val context: Context, private val showSheet: () -> Boolean) : Phone {
    private val packages = context.packageManager
    private val jobs = context.getSystemService(JobScheduler::class.java)
    private val notices = context.getSystemService(NotificationManager::class.java)

    override fun now(): Long = System.currentTimeMillis()

    override fun reach(): Reach = UnderlyingNetwork.use(context) { it.reach }

    override fun permitted(): Boolean = packages.canRequestPackageInstalls()

    override fun inUse(): Boolean = context.getSystemService(PowerManager::class.java).isInteractive

    override fun freeSpace(): Long = context.filesDir.usableSpace

    override fun read(apk: File): AppPackage? = packages.getPackageArchiveInfo(apk.path, SIGNERS)?.let(::describe)

    /** This app as it is installed. */
    fun own(): AppPackage = describe(packages.getPackageInfo(context.packageName, SIGNERS))

    override fun installedAt(): Long = packages.getPackageInfo(context.packageName, 0).lastUpdateTime

    @Suppress("DEPRECATION")
    private fun describe(info: PackageInfo): AppPackage {
        val signers = info.signingInfo?.apkContentsSigners ?: info.signatures
        val digest = MessageDigest.getInstance("SHA-256")
        val certificates = signers.orEmpty().map { signer ->
            digest.digest(signer.toByteArray()).joinToString("") { "%02x".format(it) }
        }
        return AppPackage(info.packageName, info.versionName, info.longVersionCode, certificates.toSet())
    }

    override fun install(apk: File, byHand: Boolean, opened: (Int) -> Unit) {
        val installer = packages.packageInstaller
        val params = PackageInstaller.SessionParams(PackageInstaller.SessionParams.MODE_FULL_INSTALL).apply {
            setAppPackageName(context.packageName)
            setSize(apk.length())
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                setRequireUserAction(PackageInstaller.SessionParams.USER_ACTION_NOT_REQUIRED)
            }
        }
        val id = installer.createSession(params)
        opened(id)
        installer.openSession(id).use { session ->
            session.openWrite(apk.name, 0, apk.length()).use { out ->
                apk.inputStream().use { it.copyTo(out) }
                session.fsync(out)
            }
            // Android fills the answer in, so the intent has to be one it may change.
            val changeable = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) PendingIntent.FLAG_MUTABLE else 0
            val answer = Intent(context, UpdateAnswer::class.java).putExtra(UpdateAnswer.BY_HAND, byHand)
            val pending = PendingIntent.getBroadcast(context, id, answer, changeable or PendingIntent.FLAG_UPDATE_CURRENT)
            session.commit(pending.intentSender)
        }
    }

    override fun abandon(session: Int) {
        runCatching { packages.packageInstaller.abandonSession(session) }
    }

    override fun keepChecking() = plan(UpdateJobs.CHECK) {
        setPeriodic(CHECK_MILLIS)
        setRequiredNetworkType(JobInfo.NETWORK_TYPE_ANY)
    }

    override fun awaitWifi() = plan(UpdateJobs.DOWNLOAD) { setRequiredNetworkType(JobInfo.NETWORK_TYPE_UNMETERED) }

    override fun awaitIdle() = plan(UpdateJobs.INSTALL) { setRequiresDeviceIdle(true) }

    /** A job already set stays as it is: setting it again would start its wait, or itself, anew. */
    private fun plan(id: Int, conditions: JobInfo.Builder.() -> Unit) {
        if (jobs.getPendingJob(id) != null) return
        val job = JobInfo.Builder(id, ComponentName(context, UpdateJobs::class.java)).setPersisted(true)
        val set = jobs.schedule(job.apply(conditions).build())
        if (set != JobScheduler.RESULT_SUCCESS) log("Android refused job $id")
    }

    override fun cancelPlans() {
        jobs.cancel(UpdateJobs.DOWNLOAD)
        jobs.cancel(UpdateJobs.INSTALL)
    }

    /** A store took the app over: nothing of the updater runs any more. */
    fun forget() {
        jobs.cancel(UpdateJobs.CHECK)
        cancelPlans()
        clearNotices()
    }

    /** By a notification; the sheet says it when there can be none and the app is open. */
    override fun tellPermission(version: String): Boolean = post(
        PERMISSION_ID,
        UpdateStrings.isOut(version),
        UpdateStrings.ALLOW_BODY,
        UpdateStrings.ALLOW_UPDATES,
        ACTION_ALLOW,
    ) || showSheet()

    override fun tellReady(version: String): Boolean = post(
        READY_ID,
        UpdateStrings.readyToInstall(version),
        UpdateStrings.READY_BODY,
        UpdateStrings.INSTALL_NOW,
        ACTION_INSTALL,
    )

    override fun clearNotices() {
        notices.cancel(PERMISSION_ID)
        notices.cancel(READY_ID)
    }

    private fun post(id: Int, title: String, body: String, button: String, action: String): Boolean {
        notices.createNotificationChannel(
            NotificationChannel(CHANNEL, UpdateStrings.CHANNEL, NotificationManager.IMPORTANCE_LOW)
                .apply { description = UpdateStrings.CHANNEL_BODY },
        )
        val silenced = notices.getNotificationChannel(CHANNEL)?.importance == NotificationManager.IMPORTANCE_NONE
        if (!notices.areNotificationsEnabled() || silenced) return false
        val notification = Notification.Builder(context, CHANNEL)
            .setSmallIcon(R.drawable.ic_stat_groupn)
            .setContentTitle(title)
            .setContentText(body)
            .setStyle(Notification.BigTextStyle().bigText(body))
            .setContentIntent(open(ACTION_SHOW))
            .addAction(Notification.Action.Builder(null, button, open(action)).build())
            .setAutoCancel(true)
            .build()
        notices.notify(id, notification)
        return true
    }

    private fun open(action: String): PendingIntent = PendingIntent.getActivity(
        context,
        0,
        Intent(action).setClassName(context, DOOR).addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP),
        PendingIntent.FLAG_IMMUTABLE,
    )

    override fun log(message: String) {
        Log.i(TAG, message)
    }

    companion object {
        /** The main activity by a name that only GrouPN itself may open, so no other app installs. */
        const val DOOR = "tech.mehran.groupn.update.UpdateDoor"

        /** What the notifications open the app with: Settings, and there the sheet or the install. */
        const val ACTION_SHOW = "tech.mehran.groupn.UPDATES"
        const val ACTION_ALLOW = "tech.mehran.groupn.ALLOW_UPDATES"
        const val ACTION_INSTALL = "tech.mehran.groupn.INSTALL_UPDATE"

        private const val CHANNEL = "updates"
        private const val PERMISSION_ID = 4
        private const val READY_ID = 5
        private val CHECK_MILLIS = TimeUnit.HOURS.toMillis(6)

        /** Android 10 reads an APK file's certificates only when asked for them the old way too. */
        @Suppress("DEPRECATION")
        private const val SIGNERS = PackageManager.GET_SIGNING_CERTIFICATES or PackageManager.GET_SIGNATURES
    }
}
