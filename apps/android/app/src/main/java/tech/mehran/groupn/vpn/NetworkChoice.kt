package tech.mehran.groupn.vpn

import android.content.Context
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow

/** The network the phone is on, as far as GrouPN tells networks apart. */
sealed interface NetworkNow {
    /** `name` is null when Android does not tell it: no location access, or location off. */
    data class Wifi(val name: String?) : NetworkNow

    data object Mobile : NetworkNow

    /** Ethernet and the rest: GrouPN never turns itself off on them. */
    data object Other : NetworkNow

    data object None : NetworkNow
}

/** "Use GrouPN on": all networks, or only the Wi-Fi names and mobile data chosen (M4.0, 5a). */
data class NetworkChoice(
    val onlyChosen: Boolean = false,
    val wifi: Set<String> = emptySet(),
    val mobile: Boolean = true,
) {
    /**
     * Whether GrouPN runs on `now`. A Wi-Fi whose name cannot be read leaves it on, as does no
     * network at all (nothing to decide yet).
     */
    fun allows(now: NetworkNow): Boolean = when {
        !onlyChosen -> true
        now is NetworkNow.Wifi -> now.name == null || now.name in wifi
        now == NetworkNow.Mobile -> mobile
        else -> true
    }
}

/**
 * The app's own settings, kept in its private preferences: the network choice, the Wi-Fi names
 * seen, the alerts switch, and whether the user wants GrouPN on (so a network it may run on
 * again turns it back on).
 */
class AppSettings private constructor(context: Context) {
    private val prefs = context.getSharedPreferences(FILE, Context.MODE_PRIVATE)

    private val choiceFlow = MutableStateFlow(readChoice())
    val choice: StateFlow<NetworkChoice> = choiceFlow

    private val seenFlow = MutableStateFlow(readSeen())

    /** Wi-Fi names seen, with when (Unix milliseconds), newest first. */
    val seen: StateFlow<List<Pair<String, Long>>> = seenFlow

    private val alertsFlow = MutableStateFlow(prefs.getBoolean(KEY_ALERTS, true))
    val alerts: StateFlow<Boolean> = alertsFlow

    fun setChoice(choice: NetworkChoice) {
        prefs.edit()
            .putBoolean(KEY_ONLY_CHOSEN, choice.onlyChosen)
            .putStringSet(KEY_WIFI, choice.wifi)
            .putBoolean(KEY_MOBILE, choice.mobile)
            .apply()
        choiceFlow.value = choice
    }

    /** Remembers a Wi-Fi name the phone joined, for the list of networks to choose from. */
    fun saw(name: String, at: Long) {
        val seen = (seenFlow.value.filterNot { it.first == name } + (name to at))
            .sortedByDescending { it.second }
            .take(MAX_SEEN)
        prefs.edit().putStringSet(KEY_SEEN, seen.map { (name, at) -> "$at$SEP$name" }.toSet()).apply()
        seenFlow.value = seen
    }

    fun setAlerts(on: Boolean) {
        prefs.edit().putBoolean(KEY_ALERTS, on).apply()
        alertsFlow.value = on
    }

    /** Whether the user left GrouPN connected: the last Connect or Disconnect. */
    var wanted: Boolean
        get() = prefs.getBoolean(KEY_WANTED, false)
        set(value) = prefs.edit().putBoolean(KEY_WANTED, value).apply()

    private fun readChoice() = NetworkChoice(
        onlyChosen = prefs.getBoolean(KEY_ONLY_CHOSEN, false),
        wifi = prefs.getStringSet(KEY_WIFI, emptySet()).orEmpty().toSet(),
        mobile = prefs.getBoolean(KEY_MOBILE, true),
    )

    private fun readSeen(): List<Pair<String, Long>> = prefs.getStringSet(KEY_SEEN, emptySet()).orEmpty()
        .mapNotNull { entry ->
            val at = entry.substringBefore(SEP).toLongOrNull() ?: return@mapNotNull null
            entry.substringAfter(SEP) to at
        }
        .sortedByDescending { it.second }

    companion object {
        private const val FILE = "settings"
        private const val KEY_ONLY_CHOSEN = "only_chosen"
        private const val KEY_WIFI = "wifi"
        private const val KEY_MOBILE = "mobile"
        private const val KEY_SEEN = "seen"
        private const val KEY_ALERTS = "alerts"
        private const val KEY_WANTED = "wanted"
        private const val SEP = '|'
        private const val MAX_SEEN = 20

        @Volatile
        private var instance: AppSettings? = null

        fun of(context: Context): AppSettings = instance ?: synchronized(this) {
            instance ?: AppSettings(context.applicationContext).also { instance = it }
        }
    }
}
