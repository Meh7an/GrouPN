package tech.mehran.groupn.update

import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.provider.Settings
import android.util.Log
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.LocalContext
import androidx.lifecycle.compose.LifecycleResumeEffect
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import java.io.File
import java.util.concurrent.Executors
import kotlin.concurrent.thread
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import tech.mehran.groupn.Strings
import tech.mehran.groupn.ui.StoreUpdates

/**
 * How this build of the app updates itself. The Google Play build has an object of the same name
 * that leaves updates to the store; the app calls either without knowing which.
 */
object AppUpdates {
    /** The application id of the releases; a build for development has another. */
    private const val RELEASE_ID = "tech.mehran.groupn"
    private const val FOLDER = "update"
    private const val STATE_FILE = "state"
    private const val CLOCK_MILLIS = 30_000L

    private val worker = Executors.newSingleThreadExecutor { work -> Thread(work, "groupn-update") }

    private val sheetFlow = MutableStateFlow(false)

    /** Whether the user has the app in front of them. */
    @Volatile
    var onScreen = false
        private set

    /** The job whose work runs now. */
    @Volatile
    private var job: Int? = null

    private var updater: Updater? = null

    /** Null for a copy whose updates are not GrouPN's to install. */
    @Synchronized
    private fun updater(context: Context): Updater? {
        updater?.let { return it }
        val app = context.applicationContext
        if (source(app) != Source.Releases) return null
        val phone = AndroidPhone(app, ::showSheet)
        val own = phone.own()
        val folder = File(app.filesDir, FOLDER)
        val releases = AndroidReleases(app, own.versionName.orEmpty())
        val made = Updater(UpdateStateFile(File(folder, STATE_FILE)), folder, own, Build.VERSION.SDK_INT, releases, phone)
        made.started()
        updater = made
        UnderlyingNetwork.onFree(app) { work(app) { if (it.waitsForWifi()) it.goOn() } }
        return made
    }

    fun source(context: Context): Source {
        val packages = context.packageManager
        val name = context.packageName
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.R) {
            @Suppress("DEPRECATION")
            return UpdateRules.source(name, RELEASE_ID, packages.getInstallerPackageName(name), null)
        }
        val from = packages.getInstallSourceInfo(name)
        val kind = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) from.packageSource else null
        return UpdateRules.source(name, RELEASE_ID, from.installingPackageName, kind)
    }

    /** Runs `block` after the work before it, for the job `id` if one asked; then `done`. */
    fun work(context: Context, id: Int? = null, done: () -> Unit = {}, block: (Updater) -> Unit) {
        worker.execute {
            job = id
            try {
                updater(context)?.let(block)
            } catch (error: RuntimeException) {
                Log.w(TAG, "the updater failed", error)
            } finally {
                job = null
                done()
            }
        }
    }

    /** Ends the download that job `id` runs. */
    fun stop(id: Int) {
        if (job == id) updater?.stopDownload()
    }

    /** The app starts, or was just replaced by a newer version. */
    fun start(context: Context) {
        val app = context.applicationContext
        worker.execute {
            runCatching { if (updater(app) == null) AndroidPhone(app, ::showSheet).forget() }
                .onFailure { Log.w(TAG, "the updater did not start", it) }
        }
    }

    /** Whether `intent` came from one of the updater's notifications; the app then opens Settings. */
    fun follow(context: Context, intent: Intent): Boolean {
        if (intent.component?.className != AndroidPhone.DOOR) return false
        when (intent.action) {
            AndroidPhone.ACTION_ALLOW -> {
                work(context) { AndroidPhone(context.applicationContext, ::showSheet).clearNotices() }
                sheetFlow.value = true
            }
            AndroidPhone.ACTION_INSTALL -> work(context, block = Updater::installNow)
        }
        return true
    }

    private fun showSheet(): Boolean {
        if (onScreen) sheetFlow.value = true
        return onScreen
    }

    /** Settings' Updates. */
    @Composable
    fun Section() {
        val context = LocalContext.current
        val from by produceState<Source?>(null) { value = source(context) }
        when (val source = from) {
            null -> Unit
            Source.Releases -> OwnUpdates(context)
            Source.Nowhere -> StoreUpdates(UpdateStrings.NOWHERE, UpdateStrings.NOWHERE_BODY, null)
            is Source.FromStore -> if (source.installer == GooglePlay.PACKAGE) {
                GooglePlay.Updates()
            } else {
                val name = remember(source) { label(context.packageManager, source.installer) }
                StoreUpdates(Strings.storeUpdates(name), Strings.STORE_UPDATES_BODY, null)
            }
        }
    }

    private fun label(packages: PackageManager, name: String): String =
        runCatching { packages.getApplicationLabel(packages.getApplicationInfo(name, 0)).toString() }.getOrDefault(name)

    @Composable
    private fun OwnUpdates(context: Context) {
        val updater = remember { updater(context) } ?: return
        val state by updater.state.collectAsStateWithLifecycle()
        val doing by updater.doing.collectAsStateWithLifecycle()
        val reach by updater.reach.collectAsStateWithLifecycle()
        var permitted by remember { mutableStateOf(true) }
        LifecycleResumeEffect(Unit) {
            permitted = context.packageManager.canRequestPackageInstalls()
            onPauseOrDispose { }
        }
        val now by produceState(System.currentTimeMillis(), state) {
            while (true) {
                value = System.currentTimeMillis()
                delay(CLOCK_MILLIS)
            }
        }
        val own = remember { context.packageManager.getPackageInfo(context.packageName, 0).versionName.orEmpty() }
        UpdatesSection(
            UpdateText.look(state, doing, reach, permitted, Build.VERSION.SDK_INT, own, now),
            state.automatic,
            UpdateText.automatic(Build.VERSION.SDK_INT),
            setAutomatic = { on ->
                thread(name = "groupn-update-switch") {
                    updater.setAutomatic(on)
                    work(context, block = Updater::goOn)
                }
            },
            act = { action ->
                when (action) {
                    UpdateAction.CHECK -> work(context) { it.check(byHand = true) }
                    UpdateAction.DOWNLOAD -> work(context, block = Updater::download)
                    UpdateAction.INSTALL -> work(context, block = Updater::installNow)
                    UpdateAction.ALLOW -> sheetFlow.value = true
                }
            },
        )
    }

    /** What may show over any screen: the sheet before Android's own page for the permission. */
    @Composable
    fun Sheets() {
        val context = LocalContext.current
        val shown by sheetFlow.collectAsStateWithLifecycle()
        LifecycleResumeEffect(Unit) {
            onScreen = true
            work(context, block = Updater::goOn)
            onPauseOrDispose { onScreen = false }
        }
        if (!shown) return
        AllowSheet(
            accept = {
                sheetFlow.value = false
                val page = Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, Uri.parse("package:${context.packageName}"))
                runCatching { context.startActivity(page) }
                    .onFailure { Log.w(TAG, "Android has no page for the permission: ${it.message}") }
            },
            decline = { sheetFlow.value = false },
        )
    }
}
