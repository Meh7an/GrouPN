package tech.mehran.groupn.update

/** The network an update could come over, under any VPN. */
enum class Reach {
    NONE,

    /** Mobile data, or a Wi-Fi that Android counts as metered (a phone's hotspot). */
    METERED,

    /** Wi-Fi or a cable, unmetered. */
    FREE,
}

/** An installed app or an APK file, as Android describes it. */
data class AppPackage(
    val id: String,
    val versionName: String?,
    val versionCode: Long,
    /** The SHA-256 of each certificate that signed it. */
    val certificates: Set<String>,
)

/** Where the app's updates come from. */
sealed interface Source {
    /** GrouPN's own releases, through the updater. */
    data object Releases : Source

    /** The store that installed the app, by its package. */
    data class FromStore(val installer: String) : Source

    /** Nowhere: this copy has another application id than the releases. */
    data object Nowhere : Source
}

/** What the updater does next by itself. */
enum class Next {
    NOTHING,

    /** Download now. */
    DOWNLOAD,

    /** Download once the phone is on a [Reach.FREE] network. */
    AWAIT_WIFI,

    /** Install once the phone is not in use. */
    AWAIT_IDLE,

    /** Tell the user that the install permission is missing. */
    TELL_PERMISSION,

    /** Tell the user that the update waits for their word. */
    TELL_READY,
}

/** The updater's decisions, apart from Android so they can be tested. */
object UpdateRules {
    /** The first Android that installs an app's own update without asking. */
    const val SILENT_SDK = 31

    /**
     * How long Android asks again after a try, successful or not (seen on Android 17: asked at 16
     * seconds and before, not at 35).
     */
    const val TRY_GAP_MILLIS = 40_000L

    /** The room an install needs, in sizes of the APK: the download, Android's copy and its code. */
    private const val ROOM = 5

    private const val STORE_SOURCE = 2

    private val STORES = setOf(
        "com.android.vending",
        "com.amazon.venezia",
        "com.huawei.appmarket",
        "com.sec.android.app.samsungapps",
        "com.xiaomi.mipicks",
        "org.fdroid.fdroid",
    )

    /**
     * Whose updates the app takes, from the package Android says installed it and that package's
     * own word for the kind of source (Android 13's `packageSource`).
     */
    fun source(appId: String, releaseId: String, installer: String?, packageSource: Int?): Source = when {
        installer != null && installer != appId && (installer in STORES || packageSource == STORE_SOURCE) ->
            Source.FromStore(installer)
        appId != releaseId -> Source.Nowhere
        else -> Source.Releases
    }

    fun reach(connected: Boolean, cellular: Boolean, unmetered: Boolean): Reach = when {
        !connected -> Reach.NONE
        unmetered && !cellular -> Reach.FREE
        else -> Reach.METERED
    }

    fun next(state: UpdateState, reach: Reach, permitted: Boolean, sdk: Int): Next = when {
        !state.automatic || state.version == null || state.session != null || settled(state) -> Next.NOTHING
        !permitted -> if (state.permissionTold) Next.NOTHING else Next.TELL_PERMISSION
        !state.ready -> if (reach == Reach.FREE) Next.DOWNLOAD else Next.AWAIT_WIFI
        asks(state, sdk) -> if (state.readyTold) Next.NOTHING else Next.TELL_READY
        else -> Next.AWAIT_IDLE
    }

    /** Whether a release stays as it is until the user or a newer one changes that. */
    private fun settled(state: UpdateState): Boolean = when (state.problem) {
        Problem.INSTALL, Problem.CANCELED, Problem.UNSIGNED, Problem.WRONG_FILE -> true
        Problem.CHECK, Problem.DOWNLOAD, Problem.SPACE, null -> false
    }

    /** Whether Android asks the user before it installs this update. */
    fun asks(state: UpdateState, sdk: Int): Boolean = sdk < SILENT_SDK || state.asks

    /** Whether Android would ask only because of a try just before. */
    fun tooSoon(state: UpdateState, now: Long): Boolean =
        state.triedAt?.let { now - it in 0 until TRY_GAP_MILLIS } ?: false

    fun room(size: Long): Long = size * ROOM

    /** Whether the app at `installed` still has release `version` to come. */
    fun newer(version: String, installed: String?): Boolean {
        val parts = numbers(version) ?: return false
        val own = installed?.let(::numbers) ?: return false
        return parts.zip(own).firstOrNull { (one, other) -> one != other }?.let { (one, other) -> one > other } ?: false
    }

    private fun numbers(version: String): List<Int>? =
        version.split('.').map { it.toIntOrNull() ?: return null }.takeIf { it.size == 3 }

    /** Whether `file` is release `version` of the app `own`: Android would refuse any other. */
    fun fits(own: AppPackage, file: AppPackage?, version: String): Boolean = file != null &&
        file.id == own.id &&
        file.versionName == version &&
        file.versionCode > own.versionCode &&
        file.certificates.isNotEmpty() &&
        file.certificates == own.certificates
}
