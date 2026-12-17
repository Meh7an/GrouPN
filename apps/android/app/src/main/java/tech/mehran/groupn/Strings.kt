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
}
