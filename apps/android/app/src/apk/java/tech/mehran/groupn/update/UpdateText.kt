package tech.mehran.groupn.update

import tech.mehran.groupn.Strings

/** The updater's words, on the Settings page, its sheet and its notifications. */
object UpdateStrings {
    const val AUTOMATIC = "Install updates automatically"
    const val AUTOMATIC_SILENT = "Downloads on Wi-Fi and installs while you're not using the phone."
    const val AUTOMATIC_ASKS = "Downloads on Wi-Fi, then Android asks you to install."

    const val CHECK_NOW = "Check now"
    const val DOWNLOAD_NOW = "Download now"
    const val INSTALL_NOW = "Install now"
    const val ALLOW_UPDATES = "Allow updates"

    const val NOT_CHECKED = "Not checked yet"
    const val CHECKS_EVERY = "GrouPN looks for a new release about every 6 hours."
    const val CHECKING = "Checking for a new release…"
    const val NEWEST = "You have the newest release"
    const val CHECK_FAILED = "Couldn't check for a new release"
    const val CHECK_FAILED_BODY =
        "GitHub didn't answer. GrouPN tries again later, or check your connection and try now."
    fun checked(ago: String) = "Checked $ago"

    fun isOut(version: String) = "GrouPN $version is out"
    const val WAITS_FOR_WIFI = "It downloads on the next Wi-Fi network."
    fun usesMobileData(size: String) = "Downloading now uses $size of mobile data."
    fun downloadIs(size: String) = "The download is $size."
    const val TURN_ON_OR_INSTALL = "Turn on automatic updates, or install it now."
    const val NOT_PERMITTED = "Android doesn't let GrouPN install updates yet."

    fun downloading(version: String) = "Downloading GrouPN $version"
    const val STARTING = "Starting…"
    fun megabytes(taken: Long, total: Long) = "${taken / MEGABYTE} of ${megabytes(total)}"
    fun megabytes(bytes: Long) = "${(bytes + MEGABYTE / 2) / MEGABYTE} MB"
    fun downloadFailed(version: String) = "Couldn't download GrouPN $version"
    const val DOWNLOAD_FAILED_BODY = "The connection was lost. GrouPN tries again on Wi-Fi."
    const val DOWNLOAD_FAILED_OFF_BODY = "The connection was lost. Try again when it is back."

    fun isReady(version: String) = "GrouPN $version is ready"
    const val WAITS_FOR_IDLE = "It installs when you're not using the phone."
    const val ANDROID_ASKS = "Android asks you before it installs."
    const val DROPS = "Installing closes GrouPN, and the VPN drops for a few seconds."

    fun installing(version: String) = "Installing GrouPN $version"
    const val INSTALLING_BODY = "The VPN is back in a few seconds."
    fun wasInstalled(version: String, ago: String) = "GrouPN $version was installed $ago"
    fun installFailed(version: String) = "Couldn't install GrouPN $version"
    fun freeUp(room: String) = "The phone is out of space. Free up $room, then install it."
    const val FREE_UP_SOME = "The phone is out of space. Free up some, then install it."
    fun androidFailed(own: String) = "Android didn't finish the install. GrouPN $own keeps running, and you can try again."
    fun notInstalled(version: String?) =
        if (version == null) "The newest release wasn't installed" else "GrouPN $version wasn't installed"
    fun canceled(own: String) = "The install was canceled. GrouPN $own keeps running."
    fun unsigned(own: String) = "The release isn't signed by GrouPN, so nothing changed. GrouPN $own keeps running."
    fun wrongFile(own: String) = "Its file doesn't fit this app, so nothing changed. GrouPN $own keeps running."

    const val NOWHERE = "This copy doesn't update itself"
    const val NOWHERE_BODY = "It wasn't installed from a release of GrouPN."

    const val SHEET_TITLE = "Let GrouPN install its updates"
    const val SHEET_BODY =
        "Android needs your OK once. On the next screen, turn on \"Allow from this source\". " +
            "GrouPN installs only releases signed by GrouPN. Your hubs, rules and settings stay."
    const val OPEN_ANDROID_SETTINGS = "Open Android settings"

    const val CHANNEL = "Updates"
    const val CHANNEL_BODY = "When a new version of GrouPN needs you"
    const val ALLOW_BODY = "Allow GrouPN to install its updates. You only do this once."
    fun readyToInstall(version: String) = "GrouPN $version is ready to install"
    const val READY_BODY = "Android asks you first. The VPN drops for a few seconds."

    private const val MEGABYTE = 1_000_000L
}

/** What the last row of Settings' Updates does. */
enum class UpdateAction(val label: String) {
    CHECK(UpdateStrings.CHECK_NOW),
    DOWNLOAD(UpdateStrings.DOWNLOAD_NOW),
    INSTALL(UpdateStrings.INSTALL_NOW),
    ALLOW(UpdateStrings.ALLOW_UPDATES),
}

/** How updates stand, and the one thing to do about it; `progress` is a download's, 0 to 1. */
data class UpdateLook(
    val title: String,
    val body: String,
    val action: UpdateAction,
    val enabled: Boolean = true,
    val progress: Float? = null,
)

/** Settings' Updates as text (design/screens/ScreenAndroidUpdates.html). */
object UpdateText {
    private const val DAY_MILLIS = 24 * 60 * 60 * 1000L

    fun automatic(sdk: Int): String =
        if (sdk < UpdateRules.SILENT_SDK) UpdateStrings.AUTOMATIC_ASKS else UpdateStrings.AUTOMATIC_SILENT

    fun look(
        state: UpdateState,
        doing: Doing,
        reach: Reach,
        permitted: Boolean,
        sdk: Int,
        own: String,
        now: Long,
    ): UpdateLook = when (doing) {
        Doing.Checking -> UpdateLook(
            UpdateStrings.CHECKING,
            checked(state, now) ?: UpdateStrings.CHECKS_EVERY,
            UpdateAction.CHECK,
            enabled = false,
        )
        is Doing.Downloading -> UpdateLook(
            UpdateStrings.downloading(state.version.orEmpty()),
            doing.total?.let { UpdateStrings.megabytes(doing.taken, it) } ?: UpdateStrings.STARTING,
            UpdateAction.INSTALL,
            enabled = false,
            progress = doing.total?.takeIf { it > 0 }?.let { (doing.taken.toFloat() / it).coerceIn(0f, 1f) },
        )
        Doing.Installing -> UpdateLook(
            UpdateStrings.installing(state.version.orEmpty()),
            UpdateStrings.INSTALLING_BODY,
            UpdateAction.INSTALL,
            enabled = false,
        )
        Doing.Nothing -> refused(state, own)
            ?: state.version?.let { release(state, it, reach, permitted, sdk, own) }
            ?: nothingNew(state, now)
    }

    private fun refused(state: UpdateState, own: String): UpdateLook? = when (state.problem) {
        Problem.UNSIGNED ->
            UpdateLook(UpdateStrings.notInstalled(null), UpdateStrings.unsigned(own), UpdateAction.CHECK)
        Problem.WRONG_FILE ->
            UpdateLook(UpdateStrings.notInstalled(state.version), UpdateStrings.wrongFile(own), UpdateAction.CHECK)
        else -> null
    }

    private fun nothingNew(state: UpdateState, now: Long): UpdateLook {
        val checked = checked(state, now)
        val installedAt = state.installedAt?.takeIf { now - it in 0 until DAY_MILLIS }
        return when {
            state.problem == Problem.CHECK ->
                UpdateLook(UpdateStrings.CHECK_FAILED, UpdateStrings.CHECK_FAILED_BODY, UpdateAction.CHECK)
            state.installed != null && installedAt != null -> UpdateLook(
                UpdateStrings.wasInstalled(state.installed, ago(installedAt, now)),
                listOfNotNull("${UpdateStrings.NEWEST}.", checked).joinToString(" "),
                UpdateAction.CHECK,
            )
            checked == null -> UpdateLook(UpdateStrings.NOT_CHECKED, UpdateStrings.CHECKS_EVERY, UpdateAction.CHECK)
            else -> UpdateLook(UpdateStrings.NEWEST, checked, UpdateAction.CHECK)
        }
    }

    private fun release(
        state: UpdateState,
        version: String,
        reach: Reach,
        permitted: Boolean,
        sdk: Int,
        own: String,
    ): UpdateLook {
        val size = state.size?.let(UpdateStrings::megabytes)
        return when {
            !permitted -> UpdateLook(UpdateStrings.isOut(version), UpdateStrings.NOT_PERMITTED, UpdateAction.ALLOW)
            state.problem == Problem.CANCELED ->
                UpdateLook(UpdateStrings.notInstalled(version), UpdateStrings.canceled(own), UpdateAction.INSTALL)
            state.problem == Problem.INSTALL ->
                UpdateLook(UpdateStrings.installFailed(version), UpdateStrings.androidFailed(own), UpdateAction.INSTALL)
            state.problem == Problem.SPACE -> UpdateLook(
                UpdateStrings.installFailed(version),
                state.size?.let { UpdateStrings.freeUp(UpdateStrings.megabytes(UpdateRules.room(it))) }
                    ?: UpdateStrings.FREE_UP_SOME,
                UpdateAction.INSTALL,
            )
            state.ready -> UpdateLook(
                UpdateStrings.isReady(version),
                when {
                    UpdateRules.asks(state, sdk) -> "${UpdateStrings.ANDROID_ASKS} ${UpdateStrings.DROPS}"
                    state.automatic -> "${UpdateStrings.WAITS_FOR_IDLE} ${UpdateStrings.DROPS}"
                    else -> UpdateStrings.DROPS
                },
                UpdateAction.INSTALL,
            )
            state.problem == Problem.DOWNLOAD -> UpdateLook(
                UpdateStrings.downloadFailed(version),
                if (state.automatic) UpdateStrings.DOWNLOAD_FAILED_BODY else UpdateStrings.DOWNLOAD_FAILED_OFF_BODY,
                if (state.automatic) UpdateAction.DOWNLOAD else UpdateAction.INSTALL,
            )
            state.automatic -> UpdateLook(
                UpdateStrings.isOut(version),
                listOfNotNull(
                    UpdateStrings.WAITS_FOR_WIFI,
                    size?.let { if (reach == Reach.METERED) UpdateStrings.usesMobileData(it) else UpdateStrings.downloadIs(it) },
                ).joinToString(" "),
                UpdateAction.DOWNLOAD,
            )
            else -> UpdateLook(
                UpdateStrings.isOut(version),
                listOfNotNull(UpdateStrings.TURN_ON_OR_INSTALL, size?.let(UpdateStrings::downloadIs)).joinToString(" "),
                UpdateAction.INSTALL,
            )
        }
    }

    private fun checked(state: UpdateState, now: Long): String? =
        state.checkedAt?.let { UpdateStrings.checked(ago(it, now)) }

    private fun ago(then: Long, now: Long): String = Strings.ago(then / 1000, now / 1000)
}
