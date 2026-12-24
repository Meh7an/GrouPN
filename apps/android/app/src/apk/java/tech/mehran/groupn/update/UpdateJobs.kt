package tech.mehran.groupn.update

import android.app.job.JobParameters
import android.app.job.JobService
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.pm.PackageInstaller
import android.os.Build
import android.util.Log

/** The updater's work while the app is closed, at the times Android picks for it. */
class UpdateJobs : JobService() {
    override fun onStartJob(params: JobParameters): Boolean {
        var again = false
        AppUpdates.work(this, params.jobId, done = { jobFinished(params, again) }) { updater ->
            when (params.jobId) {
                CHECK -> updater.check(byHand = false)
                DOWNLOAD -> {
                    updater.goOn()
                    again = updater.waitsForWifi()
                }
                INSTALL -> again = !updater.installIdle()
            }
        }
        return true
    }

    /** The conditions are gone: the network, the idle phone, or the time Android gives a job. */
    override fun onStopJob(params: JobParameters): Boolean {
        AppUpdates.stop(params.jobId)
        return true
    }

    companion object {
        const val CHECK = 1
        const val DOWNLOAD = 2
        const val INSTALL = 3
    }
}

/** Android's word on an install that GrouPN asked for. An install that worked ends the process first. */
class UpdateAnswer : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val session = intent.getIntExtra(PackageInstaller.EXTRA_SESSION_ID, -1)
        val status = intent.getIntExtra(PackageInstaller.EXTRA_STATUS, PackageInstaller.STATUS_FAILURE)
        val answer = when (status) {
            PackageInstaller.STATUS_SUCCESS -> return
            PackageInstaller.STATUS_PENDING_USER_ACTION -> ask(context, intent)
            PackageInstaller.STATUS_FAILURE_ABORTED -> Answer.CANCELED
            PackageInstaller.STATUS_FAILURE_STORAGE -> Answer.NO_ROOM
            PackageInstaller.STATUS_FAILURE_CONFLICT,
            PackageInstaller.STATUS_FAILURE_INCOMPATIBLE,
            PackageInstaller.STATUS_FAILURE_INVALID,
            -> Answer.REFUSED
            else -> Answer.FAILED
        }
        if (answer != Answer.ASKING) {
            Log.i(TAG, "the installer answered $status: ${intent.getStringExtra(PackageInstaller.EXTRA_STATUS_MESSAGE)}")
        }
        val pending = goAsync()
        AppUpdates.work(context) { updater ->
            updater.answered(session, answer)
            pending.finish()
        }
    }

    /** Shows Android's question over the app, when the user is there to answer it. */
    private fun ask(context: Context, intent: Intent): Answer {
        if (!intent.getBooleanExtra(BY_HAND, false) || !AppUpdates.onScreen) return Answer.WOULD_ASK
        val question = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            intent.getParcelableExtra(Intent.EXTRA_INTENT, Intent::class.java)
        } else {
            @Suppress("DEPRECATION")
            intent.getParcelableExtra(Intent.EXTRA_INTENT)
        } ?: return Answer.FAILED
        return runCatching { context.startActivity(question.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)) }
            .fold({ Answer.ASKING }, { Answer.WOULD_ASK })
    }

    companion object {
        const val BY_HAND = "by_hand"
    }
}
