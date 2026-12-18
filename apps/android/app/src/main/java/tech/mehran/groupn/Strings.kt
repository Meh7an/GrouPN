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
        "Without it, GrouPN can't reach a hub on your Wi-Fi or your peers' addresses. Android asks you next."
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

    /** "2 h ago" from Unix seconds. */
    fun seenAgo(then: Long, now: Long): String {
        val seconds = (now - then).coerceAtLeast(0)
        return when {
            seconds < 60 -> "seen just now"
            seconds < 3600 -> "seen ${seconds / 60} min ago"
            seconds < 86_400 -> "seen ${seconds / 3600} h ago"
            seconds < 2 * 86_400 -> "seen yesterday"
            else -> "seen ${seconds / 86_400} days ago"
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
    fun anotherVpnTitle(name: String?) =
        if (name == null) "Turn off the other always-on VPN?" else "Turn off $name's always-on VPN?"
    fun anotherVpnBody(name: String?) =
        "Android runs one VPN at a time, and ${name ?: "another VPN app"} is set as always-on. Turn it off in VPN settings, then connect GrouPN."

    // Peers and services
    const val PEER_SEARCH_HINT = "desk-01 or 10.66.0.22"
    const val SEARCH_PEERS = "Search peers"
    const val PEERS_OFFLINE = "Connect in LAN or Full to see your peers."
    const val NO_PEERS = "No other peers yet."
    const val COMPUTER = "Computer"
    const val PHONE = "Phone"
    const val ONLINE = "Online"
    const val OFFLINE_PEER = "Offline"
    fun peerLine(address: String, presence: String, kind: String) = "$address · $presence · $kind"
    fun publishes(subnets: List<String>) = "Publishes " + subnets.joinToString(", ")
    const val BACK_TO_PEERS = "Back to Peers"
    fun peerAnnouncesNone(name: String) = "$name announces no services."
    const val CHECK_AGAIN = "Check again"
    const val REACHABLE = "Reachable"
    const val NOT_REACHABLE = "Not reachable"
    const val CHECKING = "Checking…"
    fun savedListAsOf(seconds: Long) = "The list from your last connection, " + seenAgo(seconds, System.currentTimeMillis() / 1000).removePrefix("seen ")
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
        "Add a domain, address or app that should always use the VPN, even while GrouPN is off. Or add one that should never use it."
    const val DOMAINS_AND_ADDRESSES = "Domains and addresses"
    const val NO_DOMAIN_RULES = "No domain or address rules."
    const val AND_SUBDOMAINS = "And subdomains"
    const val THIS_ONLY = "This name only"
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
    const val ALWAYS_VIA_VPN = "Always via VPN, even while GrouPN is off"
    const val NEVER_VIA_VPN = "Never via VPN, even while connected"
    const val APPS_THAT_GO_DIRECT = "Apps that go direct"
    const val APPS_THAT_USE_THE_VPN = "Apps that use the VPN"
    const val APP_SEARCH_HINT = "discord"
    const val SEARCH_APPS = "Search apps"
    fun chosenCount(count: Int) = "$count chosen · GrouPN itself always uses the VPN"
    const val SHOW_SYSTEM_APPS = "Show system apps"
    fun imported(always: Int, never: Int, skipped: Int) =
        "Imported $always always and $never never rules" + if (skipped > 0) "; skipped $skipped lines" else ""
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
