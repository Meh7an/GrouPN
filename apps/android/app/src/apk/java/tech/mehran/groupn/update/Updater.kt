package tech.mehran.groupn.update

import java.io.File
import java.io.IOException
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import uniffi.mobile_core.DownloadedRelease
import uniffi.mobile_core.NewestRelease
import uniffi.mobile_core.UpdateException

/** What the updater is doing at this moment. */
sealed interface Doing {
    data object Nothing : Doing

    data object Checking : Doing

    data class Downloading(val taken: Long, val total: Long?) : Doing

    data object Installing : Doing
}

/** Android's word on an install. */
enum class Answer {
    /** Android's question is on the screen. */
    ASKING,

    /** Android wants to ask, and GrouPN is not on the screen to show it. */
    WOULD_ASK,
    CANCELED,
    NO_ROOM,

    /** Another app's file, an older version, or another certificate. */
    REFUSED,
    FAILED,
}

/** GrouPN's releases, as the core reads them. Every call blocks. */
interface Releases {
    /** Throws [UpdateException]. */
    fun newest(): NewestRelease

    /** Puts the newest release's APK in `folder`; throws [UpdateException]. */
    fun download(folder: File, progress: (Long, Long?) -> Boolean): DownloadedRelease
}

/** What the updater needs of Android. */
interface Phone {
    fun now(): Long

    /** The network an update could come over; it may wait a few seconds for one. */
    fun reach(): Reach

    /** Whether Android lets GrouPN install apps. */
    fun permitted(): Boolean

    fun inUse(): Boolean

    fun freeSpace(): Long

    /** What the APK file holds; null when it is none. */
    fun read(apk: File): AppPackage?

    /** When this version of the app was installed. */
    fun installedAt(): Long

    /**
     * Hands the APK to Android, whose word comes later as an [Answer]. `opened` gets the session
     * before that. Throws [IOException] when the phone has no room.
     */
    fun install(apk: File, byHand: Boolean, opened: (Int) -> Unit)

    fun abandon(session: Int)

    /** Checks every few hours from now on, also after a restart of the phone. */
    fun keepChecking()

    fun awaitWifi()

    fun awaitIdle()

    /** Takes back [awaitWifi] and [awaitIdle]. */
    fun cancelPlans()

    /** Whether the user was told. */
    fun tellPermission(version: String): Boolean

    fun tellReady(version: String): Boolean

    fun clearNotices()

    fun log(message: String)
}

/**
 * GrouPN's own updates: finds a release, downloads it, checks it and hands it to Android. All but
 * [stopDownload] and [setAutomatic] block, and run one at a time on one thread.
 */
class Updater(
    private val saved: UpdateStateFile,
    private val folder: File,
    private val own: AppPackage,
    private val sdk: Int,
    private val releases: Releases,
    private val phone: Phone,
) {
    private val stateFlow = MutableStateFlow(saved.read())
    val state: StateFlow<UpdateState> = stateFlow

    private val doingFlow = MutableStateFlow<Doing>(Doing.Nothing)
    val doing: StateFlow<Doing> = doingFlow

    private val reachFlow = MutableStateFlow(Reach.NONE)

    /** The network at the last look. */
    val reach: StateFlow<Reach> = reachFlow

    private val apk = File(folder, APK)

    @Volatile
    private var stopped = false

    @Synchronized
    private fun change(how: UpdateState.() -> UpdateState) {
        val next = state.value.how()
        stateFlow.value = next
        runCatching { saved.write(next) }.onFailure { phone.log("the update state was not saved: ${it.message}") }
    }

    private fun next(): Next = UpdateRules.next(state.value, reachFlow.value, phone.permitted(), sdk)

    /**
     * Takes in what happened while the app did not run, such as its own update. A session of an
     * earlier process is over: Android ends the process when it installs one.
     */
    fun started() {
        val now = state.value
        val version = now.version
        if (version != null && !UpdateRules.newer(version, own.versionName)) {
            val byItself = now.session != null && version == own.versionName
            change {
                val left = withoutRelease()
                if (byItself) left.copy(installed = version, installedAt = phone.installedAt()) else left
            }
            forgetRelease()
            if (byItself) phone.log("GrouPN $version is installed")
        } else {
            now.session?.let(phone::abandon)
            if (now.session != null || (now.ready && !apk.isFile)) {
                change { copy(session = null, ready = ready && apk.isFile) }
            }
        }
        phone.keepChecking()
    }

    /** Reads the newest release, and goes on with it. */
    fun check(byHand: Boolean) {
        doingFlow.value = Doing.Checking
        val release = try {
            releases.newest()
        } catch (error: UpdateException) {
            phone.log("the check for a newer release failed: ${error.message}")
            val at = phone.now()
            change {
                when (error) {
                    is UpdateException.Unsigned -> copy(problem = Problem.UNSIGNED, checkedAt = at)
                    is UpdateException.WrongFile -> copy(problem = Problem.WRONG_FILE, checkedAt = at)
                    is UpdateException.Failed -> copy(problem = problem ?: Problem.CHECK)
                }
            }
            return
        } finally {
            doingFlow.value = Doing.Nothing
        }
        val before = state.value
        val at = phone.now()
        change {
            val after = if (release.newer) found(release.version, release.size?.toLong(), at) else upToDate(at)
            if (byHand && after.problem == Problem.WRONG_FILE) after.copy(problem = null) else after
        }
        val version = state.value.version
        if (version != before.version) {
            before.session?.let(phone::abandon)
            forgetRelease()
            phone.log(version?.let { "GrouPN $it is out" } ?: "no newer release")
        }
        goOn()
    }

    /** Takes the next step, if the updater may take it by itself. */
    fun goOn() {
        reachFlow.value = phone.reach()
        val version = state.value.version ?: return
        when (next()) {
            Next.NOTHING -> Unit
            Next.DOWNLOAD -> if (fetch(version)) goOn() else if (waitsForWifi()) phone.awaitWifi()
            Next.AWAIT_WIFI -> phone.awaitWifi()
            Next.AWAIT_IDLE -> phone.awaitIdle()
            Next.TELL_PERMISSION -> if (phone.tellPermission(version)) change { copy(permissionTold = true) }
            Next.TELL_READY -> if (phone.tellReady(version)) change { copy(readyTold = true) }
        }
    }

    /** Whether the update still has to be downloaded once there is Wi-Fi. */
    fun waitsForWifi(): Boolean = next().let { it == Next.DOWNLOAD || it == Next.AWAIT_WIFI }

    /** "Download now", over any network. */
    fun download() {
        val version = state.value.version ?: return
        if (state.value.ready || fetch(version)) goOn()
    }

    /** Downloads and checks the APK; whether it is here now. */
    private fun fetch(version: String): Boolean {
        stopped = false
        val size = state.value.size
        if (phone.freeSpace() < UpdateRules.room(size ?: 0)) {
            change { copy(problem = Problem.SPACE) }
            return false
        }
        clearFolder()
        folder.mkdirs()
        doingFlow.value = Doing.Downloading(0, size)
        val downloaded = try {
            releases.download(folder) { taken, total ->
                doingFlow.value = Doing.Downloading(taken, total ?: size)
                !stopped
            }
        } catch (error: UpdateException) {
            if (stopped) return false
            phone.log("the download of GrouPN $version failed: ${error.message}")
            val problem = when (error) {
                is UpdateException.Unsigned -> Problem.UNSIGNED
                is UpdateException.WrongFile -> Problem.WRONG_FILE
                is UpdateException.Failed -> Problem.DOWNLOAD
            }
            change { copy(problem = problem) }
            return false
        } finally {
            doingFlow.value = Doing.Nothing
        }
        // A newer release may have come out since the check.
        val at = phone.now()
        if (downloaded.version != version) change { found(downloaded.version, null, at) }
        val arrived = File(downloaded.path)
        val fits = UpdateRules.fits(own, phone.read(arrived), downloaded.version)
        if (!fits || !arrived.renameTo(apk)) {
            clearFolder()
            phone.log("the APK of GrouPN ${downloaded.version} is not a newer version of this app")
            change { copy(problem = if (fits) Problem.DOWNLOAD else Problem.WRONG_FILE) }
            return false
        }
        phone.log("GrouPN ${downloaded.version} is downloaded and checked")
        change { copy(ready = true, problem = null) }
        return true
    }

    /** Ends a download that runs; [goOn] starts it again. */
    fun stopDownload() {
        stopped = true
    }

    /** "Install now": downloads the update first when it is not here yet. */
    fun installNow() {
        val version = state.value.version ?: return
        phone.clearNotices()
        if (!phone.permitted() || (!state.value.ready && !fetch(version))) return
        hand(byHand = true)
    }

    /** Installs the update while nobody uses the phone; false when it has to wait for that. */
    fun installIdle(): Boolean {
        if (next() != Next.AWAIT_IDLE) return true
        if (phone.inUse() || UpdateRules.tooSoon(state.value, phone.now())) return false
        hand(byHand = false)
        return true
    }

    private fun hand(byHand: Boolean) {
        doingFlow.value = Doing.Installing
        state.value.session?.let(phone::abandon)
        val failed = try {
            if (!apk.isFile) throw IllegalStateException("the APK is gone")
            val at = phone.now()
            phone.install(apk, byHand) { session ->
                change { copy(session = session, triedAt = at, problem = null) }
            }
            return
        } catch (error: IOException) {
            phone.log("handing the update to Android failed: ${error.message}")
            Problem.SPACE
        } catch (error: RuntimeException) {
            phone.log("Android took no update: ${error.message}")
            Problem.INSTALL
        }
        state.value.session?.let(phone::abandon)
        change { copy(session = null, ready = ready && apk.isFile, problem = failed) }
        doingFlow.value = Doing.Nothing
    }

    /** Android's word on `session`; an earlier session's no longer counts. */
    fun answered(session: Int, answer: Answer) {
        if (session != state.value.session) return
        phone.log("Android on the update: $answer")
        when (answer) {
            Answer.ASKING -> change { copy(asks = true) }
            Answer.WOULD_ASK -> {
                phone.abandon(session)
                change { copy(asks = true, session = null) }
            }
            Answer.CANCELED -> change { copy(problem = Problem.CANCELED, session = null) }
            Answer.NO_ROOM -> change { copy(problem = Problem.SPACE, session = null) }
            Answer.REFUSED -> change { copy(problem = Problem.WRONG_FILE, ready = false, session = null) }
            Answer.FAILED -> change { copy(problem = Problem.INSTALL, session = null) }
        }
        doingFlow.value = Doing.Nothing
        if (answer == Answer.WOULD_ASK) goOn()
    }

    /** The switch, at once even while a download runs; [goOn] follows it. */
    fun setAutomatic(on: Boolean) {
        change { copy(automatic = on) }
        if (on) return
        stopDownload()
        phone.cancelPlans()
        phone.clearNotices()
    }

    private fun forgetRelease() {
        clearFolder()
        phone.cancelPlans()
        phone.clearNotices()
    }

    private fun clearFolder() {
        folder.listFiles().orEmpty().filter { it.name.endsWith(APK_ENDING) }.forEach(File::delete)
    }

    private companion object {
        const val APK_ENDING = ".apk"
        const val APK = "update.apk"
    }
}
