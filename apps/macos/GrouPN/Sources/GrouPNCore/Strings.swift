/// Every string the app shows, in English (design: English only, strings externalized). The
/// wording is the Windows app's (`apps/windows/ViewModels/Strings.resx`); buttons and menu
/// items use title case, as the macOS HIG and the design ask.
public enum Strings {
    static let product = ProductInfo.name

    // Views and More
    public static let viewStatus = "Status"
    public static let viewPeers = "Peers"
    public static let viewServices = "Services"
    public static let viewRules = "Rules"
    public static let more = "More"
    public static let moreImportBundle = "Import Bundle…"
    public static let moreDiagnostics = "Diagnostics"
    public static let moreAdmin = "Admin"
    public static let back = "Back"
    public static let quit = "Quit \(product)"
    public static let quitVpnStaysOn = "Quit \(product) (VPN Stays On)"
    public static let open = "Open \(product)"
    public static let starting = "Looking for the \(product) service…"

    // The hero
    public static let actionConnect = "Connect"
    public static let actionDisconnect = "Disconnect"
    public static let actionCancel = "Cancel"
    public static let titleOff = "Off"
    public static let titleOffRulesOne = "Off · 1 rule active"
    static func titleOffRulesMany(_ count: UInt32) -> String { "Off · \(count) rules active" }
    public static let titleConnecting = "Connecting…"
    public static let titleConnected = "Connected"
    public static let titleReconnecting = "Reconnecting…"
    public static let titleDown = "VPN down"
    public static let titleDownBypassed = "VPN down, rules bypassed"
    public static let subtitleOff = "Nothing goes through the VPN"
    public static let subtitleOffRules = "Always rules still use the VPN"
    static func subtitleProfile(_ profile: String) -> String { "\(profile) profile" }
    static func subtitleConnected(_ profile: String, _ since: String) -> String {
        "\(profile) profile · since \(since)"
    }
    static func subtitleReconnecting(_ profile: String, _ at: String) -> String {
        "\(profile) profile · dropped at \(at)"
    }
    static func subtitleDown(_ profile: String, _ since: String) -> String {
        "\(profile) profile · down since \(since)"
    }

    // Profiles and exit routes
    public static let profileLan = "LAN"
    public static let profileInternet = "Internet"
    public static let profileFull = "Full"
    public static let exitReality = "REALITY"
    public static let exitCdn = "CDN fallback"

    // The route figure
    static func routeLine(_ subject: String, _ phrase: String) -> String { "\(subject) · \(phrase)" }
    static func routesName(_ lines: [String]) -> String {
        "Routes now: " + lines.joined(separator: "; ")
    }
    static let subjectLan = "LAN"
    static let subjectInternet = "Internet"
    static let subjectEverything = "Everything"
    static let subjectEverythingElse = "Everything else"
    static let alwaysRulesOne = "1 always rule"
    static func alwaysRulesMany(_ count: UInt32) -> String { "\(count) always rules" }
    static let neverRulesOne = "1 never rule"
    static func neverRulesMany(_ count: UInt32) -> String { "\(count) never rules" }
    static let routeThroughVpn = "through the VPN"
    static func routeThroughExit(_ exit: String) -> String { "through \(exit)" }
    static let routeThroughCdn = "the CDN fallback"
    static let routeDirect = "direct"
    static let routeWaiting = "waiting for the tunnel"
    static let routeUnreachable = "unreachable until the tunnel returns"
    static let routeBypassed = "direct for now"
    static let routeStarting = "Starting the tunnel to the server"

    // The Status view
    public static let profilePicker = "Profile"
    public static let profilePickerOff = "Profile to connect with"
    public static let connectWith = "Connect with"
    public static let profileHint = "You can change the profile once the tunnel is up."
    public static let myAddress = "My address"
    public static let addressNoteOff = "Reachable by peers once you connect"
    public static let copyAddress = "Copy Address"
    public static let copyMyAddress = "Copy My Address"
    public static let addressCopied = "Address copied"
    public static let exitRoute = "Exit route"
    public static let changeExitRoute = "Change Exit Route…"
    static func alwaysViaVpn(_ count: UInt32) -> String { "\(count) always via VPN" }
    static func neverViaVpn(_ count: UInt32) -> String { "\(count) never via VPN" }
    static func rulesSummary(_ always: String, _ never: String) -> String { "\(always), \(never)" }
    public static let rulesTitle = "Rules"
    static let noRules = "No rules"
    public static let editRules = "Edit Rules…"
    public static let keepsTrying = "\(product) keeps trying."
    public static let openDiagnostics = "Open Diagnostics"

    // The menu-bar item's spoken name: the design's tray tooltip
    static func summaryConnected(_ profile: String, _ since: String) -> String {
        "\(product): connected in \(profile) since \(since)."
    }
    static func summaryConnecting(_ profile: String) -> String {
        "\(product): connecting in \(profile)."
    }
    static func summaryReconnecting(_ profile: String) -> String {
        "\(product): reconnecting in \(profile)."
    }
    static let summaryOff = "\(product): off."
    static let summaryDown = "\(product): VPN down, reconnecting."
    static let summaryNotSetUp = "\(product): not set up yet."
    static let summaryUnreachable = "\(product): can't reach the \(product) service."
    static func summaryRules(_ lists: String) -> String { "\(lists)." }
    static func summaryRulesPair(_ always: String, _ never: String) -> String {
        "\(always), \(never)"
    }
    static let summaryOffRulesOne = "1 always rule still uses the VPN."
    static func summaryOffRulesMany(_ count: UInt32) -> String {
        "\(count) always rules still use the VPN."
    }
    static let summaryDownRulesOne = "1 always rule goes direct until it is back."
    static func summaryDownRulesMany(_ count: UInt32) -> String {
        "\(count) always rules go direct until it is back."
    }

    // Errors
    public static let errorUnavailable = "Can't reach the \(product) service."
    static let errorBusy = "\(product) is busy with another change. Try again in a moment."
    static let errorAgentFailure = "The \(product) service ran into a problem. Try again."
    static let errorNoProfile = "Import a bundle first."
    static let errorNotConnected = "Connect first."
    static func errorLanUnavailable(_ profile: String) -> String {
        "LAN features are off in the \(profile) profile."
    }
    static let errorServerUnreachable =
        "The server didn't answer. Check this device's internet connection."
    static func errorExitUnavailable(_ exit: String) -> String {
        "This device can't use the \(exit) exit route."
    }
    static func errorPortInUse(_ port: UInt32, _ by: String) -> String {
        "\(by) is using UDP port \(port), which the tunnel needs. Stop it, then connect again."
    }
    static func errorPortInUseUnknown(_ port: UInt32) -> String {
        "Another program is using UDP port \(port), which the tunnel needs. Stop it, then connect again."
    }
    static let errorRefused = "The \(product) service refused this."

    // The unreachable page
    public static let unreachableTitle = "Can't reach the \(product) service"
    public static let unreachableBody = """
        This app talks to the \(product) service on this device, and the service isn't \
        answering. It may be stopped or still starting. Your VPN and rules keep their last state.
        """
    public static let tryAgain = "Try Again"
    public static let retryNote = "Trying again on its own every 5 seconds."
    public static let unreachableHint =
        "The service runs as a launch daemon. Install it with the \(product) package, or restart this Mac."

    // First run and Import bundle
    public static let firstRunTitle = "Set Up \(product)"
    public static let importBundleTitle = "Import Bundle"
    public static let firstRunIntro =
        "Import the bundle file your admin made for this device. It holds this device's keys and settings."
    public static let dropHere = "Drop the bundle file here"
    public static let chooseBundle = "Choose Bundle File…"
    public static let noBundleHint = "No bundle yet? Ask your admin to create one for this device."
    public static let chooseAnother = "Choose Another…"
    public static let chooseAnotherFile = "Choose Another File…"
    public static let reviewDevice = "Device"
    public static let reviewKind = "Kind"
    public static let reviewAddress = "Address"
    public static let reviewProfiles = "Profiles"
    static let kindNodeThisComputer = "Node, this computer"
    public static let profilesAll = "LAN, Internet, Full"
    public static let startWith = "Start with"
    public static let keysNotice =
        "The bundle holds this device's private keys. \(product) keeps them in its service; delete the file after import."
    public static let importAndConnect = "Import and Connect"
    public static let importOnly = "Import Only"
    public static let bundleFileType = "\(product) bundle"
    static func errorBundleForPhone(_ name: String) -> String {
        "This bundle is for a phone. Import it in the sing-box app on \(name), and choose the bundle made for this computer here."
    }
    static let errorNotABundle =
        "This file isn't a \(product) bundle. Choose the .groupn file your admin sent."
    static let errorServiceNotRunning =
        "The \(product) service isn't running on this device, so the bundle can't be imported. Start the service, then try again."
    static let errorFileUnreadable = "This file can't be read. Choose another copy of the bundle."
}
