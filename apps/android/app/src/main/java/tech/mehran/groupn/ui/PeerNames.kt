package tech.mehran.groupn.ui

import tech.mehran.groupn.Strings
import uniffi.mobile_core.DeviceAddressRecord
import uniffi.mobile_core.DeviceRecord
import uniffi.mobile_core.NameSupport
import uniffi.mobile_core.PeerNameList
import uniffi.mobile_core.PeerNameRecord

/** A name on a peer's page. */
data class PeerNameRow(
    /** What shows and is copied: the shortest form that leads to the device. */
    val name: String,
    /** "Its own name", "Its name on office", "Set by hand", or why the full name shows. */
    val note: String,
)

/** The Names part of a peer's page. */
sealed interface DeviceNames {
    /** No name leads to the device now, or the names were not read yet. */
    data object None : DeviceNames

    /** Android asks one DNS provider only, so no name works. */
    data object Unsupported : DeviceNames

    /** `intro` says what they are for and, with several addresses, where they lead. */
    data class Shown(val intro: String, val rows: List<PeerNameRow>) : DeviceNames
}

/**
 * The names a device is reached by, as the desktop apps show them (design/DESIGN.md, "Peer names"):
 * which ones it has, the form that shows and is copied, and what stands under each. A name that does
 * not answer now is left out everywhere.
 */
data class PeerNames(
    /** The core's names; null until they were read. */
    private val list: PeerNameList?,
    /** Whether Private DNS is set to one provider, which Android then asks instead of the VPN. */
    private val hasDnsProvider: Boolean,
) {
    /** The names, where some of them work. */
    private val working: PeerNameList? get() = list?.takeUnless { hasDnsProvider || it.support == NameSupport.UNSUPPORTED }

    private class Entry(val record: PeerNameRecord, val shown: String)

    /**
     * The device's names that answer: its own on the first address's hub, its own on the others,
     * then those set by hand in the list's order. A form shows once.
     */
    private fun entries(names: PeerNameList, device: DeviceRecord): List<Entry> {
        val active = names.entries.filter { it.active }
        val own = device.addresses.flatMap { place -> active.filter { !isManual(it) && isAt(it, place) } }
        val byHand = active.filter { entry -> isManual(entry) && device.addresses.any { isAt(entry, it) } }
        return (own + byHand).map { Entry(it, shown(names, it)) }.distinctBy { it.shown }
    }

    /** The shortest form of `entry` that works. */
    private fun shown(names: PeerNameList, entry: PeerNameRecord): String = when {
        !entry.short -> entry.fullName
        names.support == NameSupport.SHORT -> entry.name
        else -> "${entry.name}.${names.zone}"
    }

    /**
     * The line under a row's state: "Also bank, files", or "Also cache, docs, 6 more"; null without
     * names set by hand. While searching, those that match come first, also a name of its own on
     * another hub.
     */
    fun also(device: DeviceRecord, query: String): String? {
        val text = query.trim()
        val matches = { name: String -> text.isNotEmpty() && name.contains(text, ignoreCase = true) }
        val names = working?.let { entries(it, device) }.orEmpty()
            .map { it.record }
            .filter { it.name != device.name && (isManual(it) || matches(it.name)) }
            .map { it.name }
            .distinct()
            .sortedByDescending(matches)
        val shown = names.take(ROW_NAMES)
        return if (shown.isEmpty()) null else Strings.peerAlso(shown, names.size - shown.size)
    }

    /** Whether one of the device's names holds `text`. */
    fun matches(device: DeviceRecord, text: String): Boolean =
        working?.let { entries(it, device) }.orEmpty().any { it.record.name.contains(text, ignoreCase = true) }

    fun page(device: DeviceRecord): DeviceNames {
        if (list == null) return DeviceNames.None
        val names = working ?: return DeviceNames.Unsupported
        val entries = entries(names, device)
        if (entries.isEmpty()) return DeviceNames.None
        val leadToFirst = device.addresses.size > 1 && entries.all { it.record.short }
        val hasOneName = device.addresses.all { it.name == device.name }
        return DeviceNames.Shown(
            if (leadToFirst) Strings.peerNamesLeadTo(device.addresses.first().address) else Strings.PEER_NAMES_USE,
            entries.map { PeerNameRow(it.shown, note(names, it.record, hasOneName)) },
        )
    }

    private fun note(names: PeerNameList, entry: PeerNameRecord, hasOneName: Boolean): String {
        val takenBy = if (entry.short) null else names.entries.firstOrNull { it.short && it.name == entry.name }
        return when {
            takenBy != null && isManual(takenBy) -> Strings.peerNameShortAnother(takenBy.hubName)
            takenBy != null -> Strings.peerNameShortElsewhere(takenBy.peer, takenBy.hubName)
            isManual(entry) -> Strings.PEER_NAME_BY_HAND
            hasOneName -> Strings.PEER_NAME_OWN
            else -> Strings.peerNameOn(entry.hubName)
        }
    }

    companion object {
        /** How many names set by hand a row shows before "6 more". */
        private const val ROW_NAMES = 2

        /** Before the first read: nothing shows about names. */
        val UNREAD = PeerNames(null, hasDnsProvider = false)

        /** Whether an admin gave the peer this name. */
        private fun isManual(entry: PeerNameRecord) = entry.name != entry.peer

        /** Whether `entry` names the peer that `place` is. */
        private fun isAt(entry: PeerNameRecord, place: DeviceAddressRecord) = entry.hub == place.hub && entry.peer == place.name
    }
}
