package tech.mehran.groupn

/** Every user-facing string, as the desktop apps keep theirs (English only in v0.2). */
object Strings {
    const val APP = "GrouPN"

    // First run
    const val ADD_THIS_PHONE = "Add this phone"
    const val ADD_THIS_PHONE_BODY =
        "Import the bundle your admin made for this device. Scan its code in the companion on a computer."
    const val CAMERA_VIEW = "Camera view, looking for a code"
    const val POINT_THE_CAMERA = "Point the camera at the code"
    const val CAMERA_NEEDED = "Allow the camera to scan the code, or open the bundle file instead."
    const val ALLOW_CAMERA = "Allow the camera"
    const val OPEN_A_BUNDLE_FILE = "Open a bundle file"
    const val NO_BUNDLE_YET = "No bundle yet? Ask your admin to add this phone."

    const val BACK_TO_SCAN = "Back to scan"
    const val CHECK_THIS_BUNDLE = "Check this bundle"
    const val CHECK_THIS_BUNDLE_BODY = "Made by your admin for this phone."
    const val DEVICE = "Device"
    const val ADDRESS = "Address"
    const val PROFILES = "Profiles"
    const val START_WITH = "Start with"
    const val KEYS_STAY = "The keys stay on this phone. GrouPN asks for the VPN permission next."
    const val IMPORT_AND_CONNECT = "Import and connect"
    const val ANDROID_PHONE = "Android phone"

    const val NOT_A_BUNDLE_TITLE = "This isn't a GrouPN bundle"
    const val NOT_A_BUNDLE_BODY =
        "Scan the code your admin shows in the companion, or open the .groupn file made for this phone."
    const val FOR_A_COMPUTER_TITLE = "This bundle is for a computer"
    fun forAComputerBody(name: String) =
        "It was made for $name. Import it in GrouPN on $name. Then ask your admin for a bundle made for this phone, and scan its code here."
    const val FOR_SING_BOX_TITLE = "This bundle is for the sing-box app"
    fun forSingBoxBody(name: String) =
        "It was made for $name with the sing-box app. Ask your admin to make $name a GrouPN phone, then scan its new code here."
    const val SCAN_AGAIN = "Scan again"
    fun importFailed(reason: String) = "Couldn't import the bundle: $reason"

    // Permissions
    const val VPN_TITLE = "Let GrouPN set up a VPN"
    const val VPN_BODY =
        "GrouPN uses Android's VPN to reach your peers and send internet traffic through your server. Android asks once."
    const val SET_UP_THE_VPN = "Set up the VPN"
    const val VPN_REFUSED_TITLE = "GrouPN needs the VPN permission"
    const val VPN_REFUSED_BODY =
        "Android didn't let GrouPN set up its VPN, so it can't connect. Try again and choose OK."
    const val TRY_AGAIN = "Try again"
    const val OPEN_VPN_SETTINGS = "Open VPN settings"
    const val LOCAL_NETWORK_TITLE = "Let GrouPN reach your local network"
    const val LOCAL_NETWORK_BODY =
        "To Android, your hub's address counts as local too. Without access, GrouPN can't show peers, services or names, and can't reach a hub on your Wi-Fi. Android asks you next."
    const val CONTINUE = "Continue"
    const val CONNECT_WITHOUT_IT = "Connect without it"
    const val NOTIFICATIONS_TITLE = "Know when the VPN goes down"
    const val NOTIFICATIONS_BODY =
        "GrouPN tells you when the VPN drops and when it is back. Its status also shows in your notifications while it runs."
    const val ALLOW_NOTIFICATIONS = "Allow notifications"
    const val NOT_NOW = "Not now"

    // Status
    const val MORE_OPTIONS = "More options"
    const val IMPORT_BUNDLE = "Import bundle…"
    const val SETTINGS = "Settings"
    const val CONNECT = "Connect"
    const val DISCONNECT = "Disconnect"
    const val CANCEL = "Cancel"
    const val CONNECT_WITH = "Connect with"
    const val MY_ADDRESS = "My address"
    const val COPY = "Copy"
    const val COPIED = "Copied"
    const val EXIT_ROUTE = "Exit route"
    const val CONNECTED = "Connected"
    const val CONNECTING = "Connecting…"
    const val RECONNECTING = "Reconnecting…"
    const val OFF = "Off"
    const val VPN_DOWN = "VPN down"
    const val NOTHING_THROUGH = "Nothing goes through the VPN"
    const val ALWAYS_STILL_USE = "Always rules still use the VPN"
    const val STARTING_TUNNEL = "Starting the tunnel to the server"
    const val EVERYTHING_DIRECT = "Everything · direct"
    const val EVERYTHING_ELSE_DIRECT = "Everything else · direct"
    fun routesNow(lines: List<String>) = "Routes now: " + lines.joinToString("; ")
    fun offWithRules(count: Int) = "Off · ${rules(count)} active"
    fun profileSince(profile: String, time: String) = "$profile profile · since $time"
    fun profileOnly(profile: String) = "$profile profile"
    fun rules(count: Int) = if (count == 1) "1 rule" else "$count rules"
    fun alwaysRules(count: Int) = if (count == 1) "1 always rule" else "$count always rules"
    fun neverRules(count: Int) = if (count == 1) "1 never rule" else "$count never rules"
    fun keptServices(count: Int) = if (count == 1) "1 kept service" else "$count kept services"
    const val NO_RULES = "No rules"

    // Settings
    const val KEEP_GROUPN_ON = "Keep GrouPN on"
    const val ALWAYS_ON_ON = "Always-on VPN is on"
    const val ALWAYS_ON_OFF = "Always-on VPN is off"
    const val ALWAYS_ON_BODY =
        "Android starts GrouPN when the phone starts and restarts it if it stops."
    const val LOCKDOWN_ON = "Block connections without VPN is on"
    const val LOCKDOWN_OFF = "Block connections without VPN is off"
    const val LOCKDOWN_BODY =
        "When on, apps can't reach the internet while GrouPN is starting or down. Never rules then can't go direct."
    const val CHANGE_IN_VPN_SETTINGS = "Change in Android's VPN settings"
    const val ALWAYS_ON_UNKNOWN =
        "Connect once to see whether always-on and blocking are set for GrouPN."

    // Settings: updates by a store
    const val UPDATES = "Updates"
    const val GOOGLE_PLAY = "Google Play"
    const val OPEN_GOOGLE_PLAY = "Open Google Play"
    const val PLAY_UPDATES_BODY = "You can change that for each app in Google Play."
    const val STORE_UPDATES_BODY = "GrouPN doesn't update itself when a store installed it."
    fun storeUpdates(store: String) = "$store updates GrouPN"

    // Notifications
    const val CHANNEL_VPN = "VPN"
    const val CHANNEL_VPN_BODY = "GrouPN's status while it runs"
    const val CHANNEL_ALERTS = "Alerts"
    const val CHANNEL_ALERTS_BODY = "When the VPN goes down and when it is back"
    const val ALERT_DOWN_BODY = "Always rules go direct until it is back."
    const val ALERT_BACK = "VPN is back"
    const val ALERT_BACK_BODY = "Always rules use the VPN again."
    const val OPEN_GROUPN = "Open GrouPN"
    const val STARTING = "Starting…"
    fun connectFailed(reason: String) = "Couldn't connect: $reason"

    // Navigation and common
    const val TAB_STATUS = "Status"
    const val TAB_PEERS = "Peers"
    const val TAB_SERVICES = "Services"
    const val TAB_RULES = "Rules"
    const val BACK = "Back"
    const val CLOSE = "Close"
    const val DONE = "Done"
    const val SAVE = "Save"
    const val ADD = "Add"
    const val LOADING = "Loading…"
    const val NO_MATCH = "Nothing matches"
    const val OFFLINE = "Connect in LAN or Full to reach your server."
    fun copyThis(text: String) = "Copy $text"
    fun remove(what: String) = "Remove $what"
    fun joinNames(names: List<String>) = when (names.size) {
        0 -> "No network"
        1 -> names[0]
        else -> names.dropLast(1).joinToString(", ") + " and " + names.last()
    }

    fun seenAgo(then: Long, now: Long): String = "seen ${ago(then, now)}"

    /** "2 h ago" from Unix seconds. */
    fun ago(then: Long, now: Long): String {
        val seconds = (now - then).coerceAtLeast(0)
        return when {
            seconds < 60 -> "just now"
            seconds < 3600 -> "${seconds / 60} min ago"
            seconds < 86_400 -> "${seconds / 3600} h ago"
            seconds < 2 * 86_400 -> "yesterday"
            else -> "${seconds / 86_400} days ago"
        }
    }

    // Status: exit route, address, network, menu
    const val DIAGNOSTICS = "Diagnostics"
    const val NETWORK = "Network"
    const val EDIT_RULES = "Edit rules"
    const val EXIT_ROUTE_BODY = "How internet traffic leaves the VPN in Internet and Full."
    const val EXIT_REALITY_BODY = "Straight to your server"
    const val EXIT_CDN_BODY = "Through Cloudflare, when REALITY is blocked"
    const val EXIT_CDN_MISSING = "Not set up on your server yet"
    const val CHANGE_MY_ADDRESS = "Change my address"
    fun addressIntro(current: String) = "Peers reach this phone at $current. Pick a free number or type one."
    const val NEW_ADDRESS = "New address"
    const val FREE_NUMBERS = "Free numbers"
    const val CHANGE_ADDRESS = "Change address"
    const val HOST_RANGE = "Choose a number from 2 to 254."
    fun addressIsYours(address: String) = "This phone has $address already."
    fun addressTaken(by: String, address: String) = "$by already uses $address. Choose another number."
    fun addressTakenBy(by: String) = "$by already uses that address. Choose another number."
    const val ADMIN_ONLY_ADDRESS = "Your server lets only an admin change this phone's address."
    const val PAUSED_TITLE = "Off on this network"
    const val PAUSED_BODY = "GrouPN turns on again on a network you chose."
    const val TURN_OFF = "Turn off"
    const val TILE_NOT_SET_UP = "Import a bundle first"
    fun tileConnected(profile: String) = "Connected · $profile"

    // Several hubs. Hub names are written as typed, without quotes.
    const val HUBS = "Hubs"
    const val HUBS_INTRO =
        "The selected hub sets your profile, exit route and services. Other connected hubs carry their own LAN and the rules that use them."
    const val MANAGE_HUBS = "Manage hubs"
    const val CHANGE_HUB = "Change hub"
    const val ADD_HUB = "Add hub"
    const val SELECTED_HUB = "Selected hub"
    const val HUB_SELECTED = "selected"
    const val HUB_SELECTING = "selecting…"
    const val HUB_LAN_ONLY = "LAN only"
    const val HUB_UNREACHABLE = "Can't be reached"
    const val PROFILE = "Profile"
    fun hubsConnected(connected: Int, count: Int) = "$connected of $count connected"
    fun hubsUnreachable(count: Int) = "$count can't be reached"
    fun hubUnreachable(names: String) = "$names can't be reached"
    fun hubLimit(count: Int) = "This phone holds $count hubs at most. Remove one to add another."
    fun hubUsedBy(rules: Int) = if (rules == 1) "1 rule still uses it" else "$rules rules still use it"
    const val HUB_KEEPS_TRYING = "GrouPN keeps trying."
    fun rulesSkipped(hub: String, rules: Int) =
        if (rules == 1) "1 rule that uses $hub is skipped until it answers." else "$rules rules that use $hub are skipped until it answers."
    fun hubOverlap(hub: String, other: String, overlay: String) =
        "$hub and $other both use $overlay. Disconnect $other first, then connect $hub."
    fun connectHub(hub: String) = "Connect $hub"
    fun disconnectHub(hub: String) = "Disconnect $hub"
    fun cancelHub(hub: String) = "Cancel $hub"
    fun moreFor(hub: String) = "More for $hub"
    fun selectHub(hub: String) = "Select $hub"
    fun copyAddressOn(hub: String) = "Copy my address on $hub"
    fun addressCopied(address: String) = "$address copied"
    fun renameHubItem(hub: String) = "Rename $hub…"
    fun removeHubItem(hub: String) = "Remove $hub…"
    fun removeHubSelected(hub: String) = "Remove $hub (select another hub first)"
    fun renameHubTitle(hub: String) = "Rename $hub"
    fun renameHubBody(hub: String) = "Only this phone uses the name. Rules that use $hub keep working."
    const val RENAME_HUB = "Rename hub"
    const val HUB_NAME_HINT = "Use letters, digits and hyphens. If another hub has the name, GrouPN adds a number."
    const val HUB_NAME_EMPTY = "Enter a name."
    const val HUB_NAME_SPACES = "A name can't contain spaces."
    const val HUB_NAME_LETTERS = "Use only letters, digits and hyphens."
    const val HUB_NAME_HYPHEN = "A name can't start or end with a hyphen."
    fun hubNameTooLong(count: Int) = "Use at most $count characters."
    fun hubNameTry(problem: String, suggestion: String) = "$problem Try $suggestion."
    fun removeHubTitle(hub: String) = "Remove $hub from this phone?"
    fun removeHubBody(hub: String) =
        "This phone disconnects from $hub and deletes its keys. To come back, you need a bundle for $hub."
    fun removeHubRules(hub: String, rules: Int) =
        if (rules == 1) {
            "1 rule uses $hub. It stays in the list but does nothing until you add $hub again."
        } else {
            "$rules rules use $hub. They stay in the list but do nothing until you add $hub again."
        }
    fun hubIsOff(hub: String) = "$hub is off"
    fun connectedTo(hub: String) = "Connected to $hub"
    fun hubsStayConnected(hubs: List<String>) = "${joinNames(hubs)} ${if (hubs.size == 1) "stays" else "stay"} connected"
    fun connectHubWith(hub: String) = "Connect $hub with"
    fun myAddressOn(hub: String) = "My address on $hub"
    fun tileHub(hub: String, profile: String) = "$hub · $profile"
    fun tileHubOff(hub: String) = "$hub off"
    fun tileHubsOn(hubs: List<String>) = "${joinNames(hubs)} on"
    fun notificationConnectedTo(hub: String, profile: String) = "Connected to $hub · $profile"
    fun lanOn(hubs: List<String>) = "LAN on ${joinNames(hubs)}"
    fun internetThrough(exit: String) = "Internet through $exit"
    fun hubBack(hub: String) = "$hub is back"
    fun hubStaysConnected(hub: String) = "$hub stays connected."
    fun rulesUseAgain(hub: String, rules: Int) = if (rules == 1) "1 rule uses $hub again." else "$rules rules use $hub again."
    const val HUB_LAN_BACK = "Its LAN can be reached again."

    // Add or replace a hub
    const val BACK_TO_HUBS = "Back to Hubs"
    const val ADD_HUB_BODY = "Scan the code your admin made for this phone on that hub, or open its bundle file."
    const val NAME_ON_THIS_PHONE = "Name on this phone"
    const val NAME_ON_THIS_PHONE_HINT = "Use letters, digits and hyphens. You can rename it later."
    const val THE_NEW_HUB = "The new hub"
    fun addHubNote(selected: String, hub: String) =
        "$selected stays your selected hub. $hub carries only its own LAN until you select it or a rule uses it."
    const val ADD_AND_CONNECT = "Add and connect"
    const val ADD_ONLY = "Add only"
    const val DELETE_THE_BUNDLE = "The bundle holds this phone's private keys. Delete the file after you add the hub."
    fun replaceHub(hub: String) = "Replace $hub"
    const val ADDRESS_NOW = "Address now"
    fun replaceHubNote(hub: String) =
        "This phone already has $hub. The new bundle replaces its keys and address. The name $hub and the rules that use it stay."

    // Networks
    const val WIFI = "Wi-Fi"
    const val MOBILE_DATA = "Mobile data"
    const val OTHER_NETWORK = "Other network"
    const val NO_NETWORK = "No network"
    const val NOT_ONE_OF_YOURS = "Not one of yours"
    const val TUNNEL_AND_DIRECT = "Tunnel and direct"
    const val IN_USE_TUNNEL_AND_DIRECT = "In use: tunnel and direct traffic"
    fun runsOn(names: List<String>) = "Runs on ${joinNames(names)} only"
    const val USE_GROUPN_ON = "Use GrouPN on"
    const val ALL_NETWORKS = "All networks"
    const val ONLY_THESE_NETWORKS = "Only these networks"
    const val NETWORKS_GROUPN_RUNS_ON = "Networks GrouPN runs on"
    const val NOW = "Now"
    const val LOCATION_FOR_NAMES =
        "Android shows Wi-Fi names only with location access. Allow it all the time, so GrouPN can check the name while the app is closed."
    const val ALLOW_LOCATION = "Allow location"
    const val NETWORK_FOOTNOTE =
        "On other networks GrouPN turns off by itself; always rules and kept services still work. Android shows Wi-Fi names only with location access."
    const val NETWORKS_AND_ALERTS = "Networks and alerts"
    const val ALERT_WHEN_DOWN = "Alert when the VPN goes down"
    const val AND_WHEN_BACK = "And when it is back"

    const val LOCAL_NETWORK = "Local network"
    const val USE_LOCAL_NETWORK = "Use the local network between devices"
    const val USE_LOCAL_NETWORK_BODY =
        "Devices on the same network reach each other without the hub, still encrypted. This phone does so only while you use it."
    const val LOCAL_NETWORK_PAUSE = "Turning this off can pause traffic between them for a few seconds."
    const val LOCAL_NETWORK_BLOCKED = "This device can't use the local network now"
    const val LOCAL_NETWORK_REFUSED = "Android doesn't let GrouPN use your local network"
    private const val LOCAL_NETWORK_COST = "this phone gets no peers, services or names"

    /** In Settings: `asks` while Android still shows its dialog, `on` while the switch is. */
    fun localNetworkMissing(asks: Boolean, on: Boolean): String {
        val until = if (asks) "Until you allow it" else "Allow it for GrouPN in Android's settings. Until then"
        val traffic = if (on) ", and traffic between your devices goes through the hub" else ""
        return "$until, $LOCAL_NETWORK_COST$traffic."
    }

    /** On Peers and Services, in place of the list. */
    fun localNetworkNeeded(asks: Boolean, severalHubs: Boolean): String {
        val local = if (severalHubs) "Your hubs' addresses count as local too." else "Your hub's address counts as local too."
        val until = if (asks) "Until you allow access" else "Allow access for GrouPN in Android's settings. Until then"
        return "$local $until, $LOCAL_NETWORK_COST. The VPN itself works."
    }
    const val ALLOW_LOCAL_NETWORK = "Allow local network access"
    const val OPEN_ANDROID_SETTINGS = "Open Android settings"
    fun hubLocalNetworkOff(hub: String) = "$hub has this turned off"
    fun hubLocalNetworkOffBody(hub: String) = "Its devices reach each other through $hub."
    fun hubTooOld(hub: String) = "$hub needs a newer version"
    fun hubTooOldBody(hub: String) = "Until then its devices reach each other through $hub."

    const val ABOUT = "About"
    fun version(name: String?) = "Version ${name ?: "unknown"}"
    const val OPEN_SOURCE_LICENSES = "Open-source licenses"
    const val OPEN_SOURCE_LICENSES_BODY = "The libraries in GrouPN and their licenses"
    const val LICENSES_UNREADABLE = "The licenses could not be read. Reinstall GrouPN to get them back."
    fun anotherVpnTitle(name: String?) =
        if (name == null) "Turn off the other always-on VPN?" else "Turn off $name's always-on VPN?"
    fun anotherVpnBody(name: String?) =
        "Android runs one VPN at a time, and ${name ?: "another VPN app"} is set as always-on. Turn it off in VPN settings, then connect GrouPN."

    // Peers and services
    fun peersOn(count: Int, hub: String, online: Int) =
        (if (count == 1) "1 peer" else "$count peers") + " on $hub · $online online"
    fun peersOf(hub: String) = "Peers on $hub"
    fun servicesOf(hub: String) = "Services on $hub"
    fun servicesOn(count: Int, hub: String) = (if (count == 1) "1 service" else "$count services") + " on $hub"
    fun onlyWhileSelected(hub: String) = "Only while $hub is selected"
    fun onlyWith(level: String, hub: String) = "$level, only with $hub"
    const val LEVEL_FULL_SHORT = "Always"

    /** An example on the selected hub's network, which `address`, this phone's own, is on. */
    fun peerSearchHint(address: String?) = "desk-01 or ${(address ?: "10.66.0.21").substringBeforeLast('.')}.22"
    const val SEARCH_PEERS = "Search peers"
    const val PEERS_OFFLINE = "Connect in LAN or Full to see your peers."
    const val NO_PEERS = "No other peers yet."
    const val COMPUTER = "Computer"
    const val PHONE = "Phone"
    const val ONLINE = "Online"
    const val OFFLINE_PEER = "Offline"
    const val PATH = "Path"
    const val PATH_LOCAL = "Local network, encrypted"
    fun pathThrough(hub: String) = "Through $hub"

    /** A no-break space, by its number since it looks like any other. */
    private val NO_BREAK = Char(0xA0).toString()

    /** A peer's line, which wraps between its parts and never inside one. */
    fun peerLine(address: String?, presence: String, kind: String, local: Boolean) =
        wrapping(listOfNotNull(address, presence, kind, LOCAL_NETWORK.takeIf { local }))

    /** `parts` as one line, which wraps between two of them and never inside one. */
    fun wrapping(parts: List<String>) = parts.joinToString("$NO_BREAK· ") { it.replace(" ", NO_BREAK) }

    /** `lines`, made by [wrapping] or not, as a screen reader takes them. */
    fun spoken(lines: List<String>) = lines.joinToString(", ").replace("$NO_BREAK· ", ", ").replace(NO_BREAK, " ")

    // Peer names
    const val PEER_NAMES = "Names"
    const val PEER_NAMES_USE = "Use them wherever you would type the address."
    const val PEER_NAME_OWN = "Its own name"
    const val PEER_NAME_BY_HAND = "Set by hand"
    const val PEER_NAMES_OFF_TITLE = "Names don't work on this phone now"
    const val PEER_NAMES_OFF_BODY =
        "Private DNS is set to one provider, so Android doesn't ask GrouPN for names. Set it to Automatic, or use the address."
    const val OPEN_NETWORK_SETTINGS = "Open network settings"

    /** The line of a device with names set by hand: "Also cache, docs, 6 more". */
    fun peerAlso(names: List<String>, more: Int) =
        "Also " + (names + listOfNotNull("$more more".takeIf { more > 0 })).joinToString(", ")

    /** [PEER_NAMES_USE] on the page of a device with several addresses. */
    fun peerNamesLeadTo(address: String) = "$PEER_NAMES_USE They lead to $address."
    fun peerNameOn(hub: String) = "Its name on $hub"

    /** Under a name whose short form leads to a peer of that name on another hub. */
    fun peerNameShortElsewhere(peer: String, hub: String) = "Its full name. The short one leads to $peer on $hub"

    /** [peerNameShortElsewhere] where that peer has another name of its own. */
    fun peerNameShortAnother(hub: String) = "Its full name. The short one leads to another device on $hub"

    // The peers of several hubs
    const val UNKNOWN_PEER = "Unknown"
    const val ADDRESSES = "Addresses"
    const val HUB_PEERS_UNKNOWN = "Its peers show as Unknown until it answers."
    const val HUB_PEERS_LATER = "Its peers show once it answers."
    fun hubPeersLater(hub: String) = "${hubUnreachable(hub)}. $HUB_PEERS_LATER"
    fun hubServicesLater(hub: String) = "${hubUnreachable(hub)}. Its services show once it answers."
    fun peersOnHubs(count: Int, hubs: Int, online: Int) =
        (if (count == 1) "1 peer" else "$count peers") + " on $hubs hubs · $online online"
    fun hubPeersUnused(hub: String) = "$hub's peers aren't listed"
    fun hubPeersUnusedBody(hub: String) = "Your Internet profile doesn't use $hub's LAN."
    fun addressOnHub(address: String, hub: String) = "$address on $hub"
    fun moreAddresses(count: Int) = "$count more"
    fun addressOn(hub: String) = "On $hub"
    fun addressOnAs(hub: String, name: String) = "On $hub, as $name"
    fun copyFrom(address: String, label: String) = "Copy $address, $label"
    fun lastSeen(ago: String) = "Last seen $ago"
    fun servicesOfSelected(hub: String) = "Services show for the selected hub, $hub."
    fun peerAnnouncesNoneOn(name: String, hub: String) = "$name announces no services on $hub."
    fun publishes(subnets: List<String>) = "Publishes " + subnets.joinToString(", ")
    const val BACK_TO_PEERS = "Back to Peers"
    fun peerAnnouncesNone(name: String) = "$name announces no services."
    const val CHECK_AGAIN = "Check again"
    const val REACHABLE = "Reachable"
    const val NOT_REACHABLE = "Not reachable"
    const val CHECKING = "Checking…"
    fun savedListAsOf(seconds: Long) = "The list from your last connection, " + ago(seconds, System.currentTimeMillis() / 1000)
    const val NO_SERVICES = "No peer announces a service yet."
    const val THIS_PHONE = "This phone"
    const val NO_LOCAL_SERVICES = "This phone announces no services."
    const val ADD_A_SERVICE = "Add a service"
    fun announce(name: String) = "Announce $name to peers"
    fun access(level: String, yours: Boolean) = "Access: " + level.replaceFirstChar(Char::lowercase) + if (yours) " · set by you" else ""
    fun accessFor(name: String) = "Access for $name"
    const val ACCESS_ON_THIS_PHONE = "Access on this phone"
    fun peersChoice(peer: String, level: String) = "$peer's choice: " + level.replaceFirstChar(Char::lowercase)
    const val LEVEL_LAN = "Follows the profile"
    const val LEVEL_INTERNET = "Also in the Internet profile"
    const val LEVEL_FULL = "Always, even while off"
    const val LEVEL_LAN_THEIR = "Follows their profile"
    const val LEVEL_INTERNET_THEIR = "Also in their Internet profile"
    const val LEVEL_FULL_THEIR = "Always, even while their GrouPN is off"
    const val NAME = "Name"
    const val NAME_NEEDED = "Give the service a name."
    const val PROTOCOL = "Protocol"
    const val PORT = "Port"
    const val PORT_RANGE = "Choose a port from 1 to 65535."
    const val ACCESS_FOR_PEERS = "Access for peers"
    const val EACH_PEER_CAN_CHANGE = "Each peer can change this for itself."
    const val ANNOUNCE_TO_PEERS = "Announce to peers"

    // Rules
    const val IMPORT_OR_EXPORT = "Import or export rules"
    const val IMPORT_RULES = "Import a rules file…"
    const val EXPORT_RULES = "Export rules…"
    const val IMPORT_A_RULES_FILE = "Import a rules file"
    const val ADD_RULE = "Add rule"
    const val ADD_A_RULE = "Add a rule"
    const val ALWAYS = "Always"
    const val NEVER = "Never"
    const val ALL = "All"
    const val APPS = "Apps"
    const val SHOW = "Show"
    const val NO_RULES_YET = "No rules yet"
    const val NO_RULES_BODY =
        "Add a domain, address, port or app that should always use the VPN, even while GrouPN is off. Or add one that should never use it."
    const val DOMAINS_AND_ADDRESSES = "Domains, addresses and ports"
    const val NO_DOMAIN_RULES = "No domain, address or port rules."
    const val AND_SUBDOMAINS = "And subdomains"
    const val THIS_ONLY = "This name only"
    const val RULE_ADDRESS = "Address"
    const val RULE_RANGE = "Address range"
    const val RULE_PORTS = "Ports"
    const val RULE_SELECTED_HUB = "selected hub"
    fun ruleThrough(hub: String) = "through $hub"
    fun ruleHubOff(hub: String) = "$hub is off, still used for this rule"
    fun ruleHubSkipped(hub: String) = "Skipped: $hub can't be reached"
    const val RULE_HUB_REMOVED = "Inactive: its hub was removed"
    fun rulesUse(hub: String) = "Always rules use $hub unless they name another hub."
    fun actionsFor(rule: String) = "Actions for $rule"
    const val EDIT_ITEM = "Edit…"
    const val MOVE_TO_ALWAYS = "Move to Always via VPN"
    const val MOVE_TO_NEVER = "Move to Never via VPN"
    fun editRule(rule: String) = "Edit $rule"
    const val SAVE_RULE = "Save rule"
    const val RULE_VALUE = "Domain, address, range or ports"
    const val RULE_VALUE_HINT = "Such as example.com, 203.0.113.0/24, tcp/443 or udp/50000-65535."
    const val RULE_PORTS_NOTE = "Port rules cover public addresses only. Your LANs are not affected."
    const val THROUGH = "Through"
    fun throughSelected(hub: String) = "Selected hub ($hub now)"
    fun throughOff(hub: String) = "$hub (off)"
    const val REMOVED_HUB = "A removed hub"
    const val REMOVED_HUB_NOTE = "This rule does nothing until you add its hub again or pick another one here."
    fun throughNote(hub: String) = "If $hub can't be reached, GrouPN skips this rule."
    fun throughNoteOff(hub: String) = "$hub is off. GrouPN still uses it for this rule, without joining its LAN."
    fun overrides(value: String) = "Overrides $value"
    const val WHICH_APPS = "Which apps use the VPN"
    const val ALL_APPS_EXCEPT = "All apps except these"
    const val ONLY_THESE_APPS = "Only these apps"
    const val ALL_EXCEPT_BODY = "Every app uses the VPN except these. They go direct."
    const val ONLY_THESE_BODY = "Only these apps use the VPN, even while GrouPN is off. The rest go direct."
    const val CHOOSE_APPS = "Choose apps"
    const val SWITCH_TO_ALL_EXCEPT = "Switch to all apps except some?"
    const val SWITCH_TO_ONLY_THESE = "Switch to only some apps?"
    fun switchClears(count: Int) =
        "Android's VPN takes one list of apps, so the ${if (count == 1) "app" else "$count apps"} chosen now will be cleared."
    const val SWITCH = "Switch"
    const val DOMAIN_OR_ADDRESS = "Domain or address"
    const val APP_RULE = "App"
    const val RULE_FOR = "Rule for"
    const val INCLUDE_SUBDOMAINS = "Include subdomains"
    const val ADD_TO = "Add to"
    const val ALWAYS_TAG = "Always via VPN"
    const val NEVER_TAG = "Never via VPN"
    const val ALWAYS_VIA_VPN = "Always via VPN, even while GrouPN is off"
    const val NEVER_VIA_VPN = "Never via VPN, even while connected"
    const val APPS_THAT_GO_DIRECT = "Apps that go direct"
    const val APPS_THAT_USE_THE_VPN = "Apps that use the VPN"
    const val APP_SEARCH_HINT = "discord"
    const val SEARCH_APPS = "Search apps"
    fun chosenCount(count: Int) = "$count chosen · GrouPN itself always uses the VPN"
    const val SHOW_SYSTEM_APPS = "Show system apps"
    fun imported(always: Int, never: Int, skipped: Int, appsWithoutHub: Int = 0) =
        "Imported $always always and $never never rules" +
            (if (skipped > 0) "; skipped $skipped lines" else "") +
            when (appsWithoutHub) {
                0 -> ""
                1 -> ". 1 app rule was added without its hub."
                else -> ". $appsWithoutHub app rules were added without their hubs."
            }
    const val EXPORTED = "Rules exported"
    fun exportFailed(reason: String) = "Couldn't export the rules: $reason"
    fun importFailed2(reason: String) = "Couldn't read the rules file: $reason"

    // Diagnostics
    const val WG_HANDSHAKE = "WireGuard handshake"
    const val EXIT = "Exit"
    const val TUN = "TUN"
    const val MTU = "MTU"
    const val UNDERLYING_NETWORK = "Underlying network"
    const val LOCAL_NETWORK_ACCESS = "Local network access"
    const val ALWAYS_ON = "Always-on"
    const val SENT_RECEIVED = "Sent / received"
    const val APP_VERSION = "App version"
    const val ALLOWED = "Allowed"
    const val NOT_ALLOWED = "Not allowed"
    const val NOT_NEEDED = "Not needed"
    const val NONE_YET = "None yet"
    const val UNKNOWN = "Unknown"
    fun handshakeAgo(seconds: Long) = if (seconds < 60) "$seconds s ago" else "${seconds / 60} min ago"
    fun alwaysOnState(on: Boolean, lockdown: Boolean) = (if (on) "On" else "Off") + " · lockdown " + (if (lockdown) "on" else "off")
    const val COPY_DETAILS = "Copy details"
    const val SHARE_LOGS = "Share logs"
    const val DETAILS_COPIED = "Details copied"
    fun shareFailed(reason: String) = "Couldn't make the logs: $reason"
}
