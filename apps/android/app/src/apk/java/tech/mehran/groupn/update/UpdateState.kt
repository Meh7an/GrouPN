package tech.mehran.groupn.update

import java.io.File
import java.util.Properties

/** What went wrong with an update last. */
enum class Problem {
    /** The newest release could not be read. */
    CHECK,

    /** Its APK did not arrive. */
    DOWNLOAD,

    /** The phone has no room for it. */
    SPACE,

    /** Android did not install it. */
    INSTALL,

    /** The user said no to Android's question. */
    CANCELED,

    /** The newest release is not signed with GrouPN's release key. */
    UNSIGNED,

    /** Its APK is not a newer version of this app, signed as this one is. */
    WRONG_FILE,
}

/**
 * What the updater remembers from one run to the next. Times are Unix milliseconds. `version` is
 * the release newer than the app, and what follows it is about that release alone.
 */
data class UpdateState(
    val automatic: Boolean = true,
    val checkedAt: Long? = null,
    val problem: Problem? = null,
    val version: String? = null,
    val size: Long? = null,
    /** Its APK is on the phone, checked. */
    val ready: Boolean = false,
    /** Android wants the user's word before it installs this one. */
    val asks: Boolean = false,
    /** Whether the user has been told that it needs the install permission. */
    val permissionTold: Boolean = false,
    /** Whether the user has been told that it waits for their word. */
    val readyTold: Boolean = false,
    /** Android's session that installs it. */
    val session: Int? = null,
    val triedAt: Long? = null,
    /** The last version that the updater installed, and when. */
    val installed: String? = null,
    val installedAt: Long? = null,
) {
    /** A check found `version`, newer than the app; what is known of another release goes. */
    fun found(version: String, size: Long?, now: Long): UpdateState {
        val same = if (version == this.version) this else withoutRelease().copy(version = version)
        val problem = same.problem.takeUnless { it == Problem.CHECK || it == Problem.UNSIGNED }
        return same.copy(checkedAt = now, size = size ?: same.size, problem = problem)
    }

    /** A check found nothing newer than the app. */
    fun upToDate(now: Long): UpdateState = withoutRelease().copy(checkedAt = now)

    fun withoutRelease(): UpdateState = copy(
        problem = null,
        version = null,
        size = null,
        ready = false,
        asks = false,
        permissionTold = false,
        readyTold = false,
        session = null,
    )
}

/** Keeps [UpdateState] in one file, which a crash leaves as it was or as it became. */
class UpdateStateFile(private val file: File) {
    /** The state saved, or a new one when there is none that can be read. */
    fun read(): UpdateState {
        val saved = Properties()
        runCatching { file.inputStream().use(saved::load) }
        fun text(key: String): String? = saved.getProperty(key)?.takeIf(String::isNotEmpty)
        fun flag(key: String, fallback: Boolean = false) = text(key)?.toBooleanStrictOrNull() ?: fallback
        return UpdateState(
            automatic = flag("automatic", fallback = true),
            checkedAt = text("checked_at")?.toLongOrNull(),
            problem = text("problem")?.let { name -> Problem.entries.firstOrNull { it.name == name } },
            version = text("version"),
            size = text("size")?.toLongOrNull(),
            ready = flag("ready"),
            asks = flag("asks"),
            permissionTold = flag("permission_told"),
            readyTold = flag("ready_told"),
            session = text("session")?.toIntOrNull(),
            triedAt = text("tried_at")?.toLongOrNull(),
            installed = text("installed"),
            installedAt = text("installed_at")?.toLongOrNull(),
        )
    }

    fun write(state: UpdateState) {
        val saved = Properties()
        fun put(key: String, value: Any?) {
            if (value != null) saved.setProperty(key, value.toString())
        }
        put("automatic", state.automatic)
        put("checked_at", state.checkedAt)
        put("problem", state.problem?.name)
        put("version", state.version)
        put("size", state.size)
        put("ready", state.ready)
        put("asks", state.asks)
        put("permission_told", state.permissionTold)
        put("ready_told", state.readyTold)
        put("session", state.session)
        put("tried_at", state.triedAt)
        put("installed", state.installed)
        put("installed_at", state.installedAt)
        file.parentFile?.mkdirs()
        val next = File(file.path + ".new")
        next.outputStream().use { out ->
            saved.store(out, null)
            out.fd.sync()
        }
        check(next.renameTo(file)) { "cannot replace ${file.name}" }
    }
}
