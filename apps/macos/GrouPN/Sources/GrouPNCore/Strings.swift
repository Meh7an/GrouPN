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
    public static let views = "Views"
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
    public static let crashLoop = "Part of \(product) keeps stopping. It tries again every minute."
    static func subtitleNoReply(_ since: String) -> String { "No reply from the server since \(since)" }
    /// The reconnect grace's note while the service's stream is away for a moment.
    public static let reconnectingToService = "Reconnecting to the \(product) service…"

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

    // The menu-bar item's right-click menu: the Windows tray menu's items
    static func trayLine(_ state: String) -> String { "\(product) · \(state)" }
    static func trayConnected(_ profile: String) -> String { "Connected in \(profile)" }
    static func trayConnecting(_ profile: String) -> String { "Connecting in \(profile)" }
    static func trayReconnecting(_ profile: String) -> String { "Reconnecting in \(profile)" }
    static let trayOff = "Off"
    static let trayDown = "VPN down, reconnecting"
    static let trayNotSetUp = "Not set up yet"
    static let trayUnreachable = "Can't reach the service"
    public static let menuProfile = "Profile"
    public static let menuExitRoute = "Exit Route"
    static func menuExitNotSetUp(_ exit: String) -> String { "\(exit) (Not Set Up Yet)" }
    static func menuCopyAddress(_ address: String) -> String { "Copy My Address (\(address))" }
    public static let menuCopyPeerAddress = "Copy Peer Address"
    static func menuAllPeers(_ count: Int) -> String { "All \(count) Peers…" }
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

    // Several hubs. Hub names are written as typed, without quotes.
    public static let hubsTitle = "Hubs"
    public static let hubsListName = "Hubs, one selected"
    public static let hubsIntro = """
        The selected hub sets your profile, exit route and services. Other connected hubs carry \
        their own LAN and the rules that use them.
        """
    public static let manageHubs = "Manage Hubs"
    public static let changeHub = "Change Hub"
    public static let addHub = "Add Hub…"
    static let addHubTitle = "Add Hub"
    static let hubOff = "Off"
    static let hubConnecting = "Connecting…"
    static let hubConnected = "Connected"
    static let hubReconnecting = "Reconnecting…"
    static let hubUnreachable = "Can't be reached"
    static let hubSelected = "selected"
    static let hubLanOnly = "LAN only"
    static let hubUsedByOne = "1 rule still uses it"
    static func hubUsedByMany(_ count: Int) -> String { "\(count) rules still use it" }
    /// "2 of 3 connected", the Hubs row and the Hubs page's summary.
    static func hubsConnected(_ connected: Int, _ count: Int) -> String {
        "\(connected) of \(count) connected"
    }
    /// "1 can't be reached", after the summary's count.
    static func hubsUnreachable(_ count: Int) -> String { "\(count) can't be reached" }
    /// "office can't be reached"; `names` may join several.
    static func hubUnreachable(_ names: String) -> String { "\(names) can't be reached" }
    /// "home and office", "home, office and lab".
    static func joinNames(_ names: [String]) -> String {
        guard let last = names.last, names.count > 1 else { return names.first ?? "" }
        return "\(names.dropLast().joined(separator: ", ")) and \(last)"
    }
    static func hubLimit(_ count: UInt32) -> String {
        "This device holds \(count) hubs at most. Remove one to add another."
    }
    /// Under a hub that can't be reached and that rules use.
    static func hubKeepsTryingRules(_ hub: String, _ rules: Int) -> String {
        rules == 1
            ? "\(keepsTrying) 1 rule that uses \(hub) is skipped until it answers."
            : "\(keepsTrying) \(rules) rules that use \(hub) are skipped until it answers."
    }
    static func hubOverlap(_ hub: String, _ other: String, _ overlay: String) -> String {
        "\(hub) and \(other) both use \(overlay). Disconnect \(other) first, then connect \(hub)."
    }
    static let errorHubGone = "That hub is no longer on this device."
    static func connectHub(_ hub: String) -> String { "Connect \(hub)" }
    static func disconnectHub(_ hub: String) -> String { "Disconnect \(hub)" }
    static func cancelHub(_ hub: String) -> String { "Cancel \(hub)" }
    static func hubOptions(_ hub: String) -> String { "More for \(hub)" }
    public static func selectHub(_ hub: String) -> String { "Select \(hub)" }
    public static func copyAddressOn(_ hub: String) -> String { "Copy My Address on \(hub)" }
    public static func renameHubItem(_ hub: String) -> String { "Rename \(hub)…" }
    public static func removeHubItem(_ hub: String) -> String { "Remove \(hub)…" }
    /// The Remove item of the selected hub, off with the reason.
    public static func removeHubSelected(_ hub: String) -> String {
        "Remove \(hub) (Select Another Hub First)"
    }
    public static let renameHub = "Rename Hub"
    static func renameHubTitle(_ hub: String) -> String { "Rename \(hub)" }
    static func renameHubNote(_ hub: String) -> String {
        "Only this device uses the name. Rules that use \(hub) keep working."
    }
    public static let hubNameLabel = "Name"
    public static let hubNameHint = """
        Use letters, digits and hyphens. If another hub has the name, \(product) adds a number.
        """
    static let hubNameEmpty = "Enter a name."
    static let hubNameSpaces = "A name can't contain spaces."
    static let hubNameLetters = "Use only letters, digits and hyphens."
    static let hubNameHyphen = "A name can't start or end with a hyphen."
    static func hubNameTooLong(_ count: Int) -> String { "Use at most \(count) characters." }
    static func hubNameTry(_ problem: String, _ suggestion: String) -> String {
        "\(problem) Try \(suggestion)."
    }
    static func removeHubTitle(_ hub: String) -> String { "Remove \(hub) from this device?" }
    static func removeHubBody(_ hub: String) -> String {
        """
        This device disconnects from \(hub) and deletes its keys. To come back, you need a \
        bundle for \(hub).
        """
    }
    static func removeHubRules(_ hub: String, _ rules: Int) -> String {
        rules == 1
            ? "1 rule uses \(hub). It stays in the list but does nothing until you add \(hub) again."
            : """
            \(rules) rules use \(hub). They stay in the list but do nothing until you add \(hub) \
            again.
            """
    }
    static func removeHub(_ hub: String) -> String { "Remove \(hub)" }

    // What VoiceOver says as a hub's state changes
    static func hubNowOff(_ hub: String) -> String { "\(hub) is off" }
    static func hubNowConnecting(_ hub: String) -> String { "\(hub) is connecting" }
    static func hubNowConnected(_ hub: String) -> String { "\(hub) is connected" }
    static func hubNowReconnecting(_ hub: String) -> String { "\(hub) is reconnecting" }

    // Status and the menu bar with several hubs
    static func titleConnectedTo(_ hub: String) -> String { "Connected to \(hub)" }
    /// "office stays connected", "office and lab stay connected".
    static func hubsStayConnected(_ names: [String]) -> String {
        "\(joinNames(names)) \(names.count == 1 ? "stays" : "stay") connected"
    }
    static func connectHubWith(_ hub: String) -> String { "Connect \(hub) with" }
    static func myAddressOn(_ hub: String) -> String { "My address on \(hub)" }
    /// A route line's phrase that names the hub first: "home, through REALITY".
    static func routeOnHub(_ hub: String, _ phrase: String) -> String { "\(hub), \(phrase)" }
    static func trayHubConnected(_ hub: String, _ profile: String) -> String {
        "\(hub) connected in \(profile)"
    }
    static func trayHubConnecting(_ hub: String, _ profile: String) -> String {
        "\(hub) connecting in \(profile)"
    }
    static func trayHubReconnecting(_ hub: String, _ profile: String) -> String {
        "\(hub) reconnecting in \(profile)"
    }
    /// The menu-bar item's sentence on the selected hub: "GrouPN: home connected in Full."
    static func summaryHub(_ state: String) -> String { "\(product): \(state)." }
    static func summaryHubSince(_ state: String, _ since: String) -> String {
        "\(product): \(state) since \(since)."
    }
    static func summaryHubsConnected(_ connected: Int, _ count: Int) -> String {
        "\(connected) of \(count) hubs connected."
    }
    /// A sentence that ends the menu-bar item's name.
    static func sentence(_ text: String) -> String { "\(text)." }
    public static let menuSelectedHub = "Selected Hub"
    public static let menuConnectedHubs = "Connected"
    public static let menuManageHubs = "Manage Hubs…"

    // Rules with several hubs
    public static let ruleThroughLabel = "Through"
    static let ruleSelectedHub = "selected hub"
    static let ruleHubRemoved = "Inactive: its hub was removed"
    static let ruleRemovedHub = "A removed hub"
    static let ruleRemovedHubNote =
        "This rule does nothing until you add its hub again or pick another one here."
    static func rulesLineConnectedTo(_ hub: String, _ profile: String) -> String {
        "Connected to \(hub) in \(profile). Always rules use \(hub) unless they name another hub."
    }
    static func ruleThrough(_ hub: String) -> String { "through \(hub)" }
    static func ruleHubOff(_ hub: String) -> String { "\(hub) is off, still used for this rule" }
    static func ruleHubSkipped(_ hub: String) -> String { "Skipped: \(hub) can't be reached" }
    static func throughSelected(_ hub: String) -> String { "Selected hub (\(hub) now)" }
    static func throughOff(_ hub: String) -> String { "\(hub) (off)" }
    static func throughNote(_ hub: String) -> String {
        "If \(hub) can't be reached, \(product) skips this rule."
    }
    static func throughNoteOff(_ hub: String) -> String {
        "\(hub) is off. \(product) still uses it for this rule, without joining its LAN."
    }

    // Peers, services and admin with several hubs
    /// "3 services on home", "10.66.0.24 on home".
    static func onHub(_ what: String, _ hub: String) -> String { "\(what) on \(hub)" }
    /// "7 peers on 2 hubs".
    static func onHubs(_ what: String, _ hubs: Int) -> String { "\(what) on \(hubs) hubs" }
    static let hubPeersUnknown = "Its peers show as Unknown until it answers."
    static let hubPeersLater = "Its peers show once it answers."
    static func hubPeersUnusedTitle(_ hub: String) -> String { "\(hub)'s peers aren't listed" }
    static func hubPeersUnusedBody(_ hub: String) -> String {
        "Your Internet profile doesn't use \(hub)'s LAN."
    }
    /// A row's last line, for the addresses it leaves out.
    static func moreAddresses(_ count: Int) -> String { "\(count) more" }
    static func moreAddressesSpoken(_ count: Int) -> String {
        count == 1 ? "1 more address" : "\(count) more addresses"
    }
    /// The label of a device's address on one hub, with the name it has there if it is another.
    static func addressOn(_ hub: String) -> String { "On \(hub)" }
    static func addressOn(_ hub: String, as name: String) -> String { "On \(hub), as \(name)" }
    static func copyAddress(_ address: String, _ label: String) -> String {
        "Copy \(address), \(label)"
    }
    // The names of a peer
    public static let peerNames = "Names"
    static let peerNamesUse = "Use them wherever you would type the address."
    /// `peerNamesUse` on the page of a device with several addresses.
    static func peerNamesLeadTo(_ address: String) -> String {
        "\(peerNamesUse) They lead to \(address)."
    }
    static func peerNamesClash(_ name: String) -> String {
        "If this Mac's network or another VPN also has a device called \(name), the short name leads there. The full name always leads here."
    }
    static let peerNameOwn = "Its own name"
    static func peerNameOn(_ hub: String) -> String { "Its name on \(hub)" }
    static let peerNameByHand = "Set by hand"
    /// Under a name whose short form leads to a peer of that name on another hub.
    static func peerNameShortElsewhere(_ peer: String, _ hub: String) -> String {
        "Its full name. The short one leads to \(peer) on \(hub)"
    }
    /// `peerNameShortElsewhere` where that peer has another name of its own.
    static func peerNameShortAnother(_ hub: String) -> String {
        "Its full name. The short one leads to another device on \(hub)"
    }
    /// The line of a device with names set by hand: "Also cache, docs, 6 more".
    static func peerAlso(_ names: [String], _ more: Int) -> String {
        let shown = names.joined(separator: nameSeparator)
        return more == 0 ? "Also \(shown)" : "Also \(shown), \(more) more"
    }
    static func copyPeerName(_ name: String) -> String { "Copy \(name)" }
    static func peerNameOptions(_ name: String) -> String { "More for \(name)" }
    public static let copyShortName = "Copy Name"
    public static let copyFullName = "Copy Full Name"
    public static let nameCopied = "Name copied"
    public static let menuCopyPeerName = "Copy Peer Name"
    public static func copyMyName(_ name: String) -> String { "Copy My Name (\(name))" }
    /// On the page of a device that is not on the selected hub.
    static func servicesOfSelected(_ hub: String) -> String {
        "Services show for the selected hub, \(hub)."
    }
    static func noServicesAnnounced(_ peer: String, on hub: String) -> String {
        "\(peer) announces no services on \(hub)."
    }
    public static func levelOnlyWhileSelected(_ hub: String) -> String {
        "Only While \(hub) Is Selected"
    }
    static func accessOnlyWhileSelected(_ line: String, _ hub: String) -> String {
        "\(line) · only while \(hub) is selected"
    }
    static func adminTitleFor(_ hub: String) -> String { "Admin for \(hub)" }
    public static let adminOtherHubNote = """
        To manage another hub, select it first. That moves your profile and services to it too.
        """
    static let adminLockedHub =
        "Admin locked when you selected another hub. Unlock it again to go on."

    // Add and replace a hub
    public static let nameOnDevice = "Name on this device"
    public static let nameOnDeviceHint =
        "Use letters, digits and hyphens. You can rename it later."
    public static let addAndConnect = "Add and Connect"
    public static let addOnly = "Add Only"
    public static let addressNow = "Address now"
    public static let reviewNewAddress = "New address"
    public static let addHubKeys = """
        The bundle holds this device's private keys. Delete the file after you add the hub.
        """
    /// Stands for the added hub while its name is not valid.
    static let addHubThis = "The new hub"
    static func addHubNote(_ selected: String, _ hub: String) -> String {
        """
        \(selected) stays your selected hub. \(hub) carries only its own LAN until you select it \
        or a rule uses it.
        """
    }
    static func replaceHub(_ hub: String) -> String { "Replace \(hub)" }
    static func replaceHubNote(_ hub: String) -> String {
        """
        This device already has \(hub). The new bundle replaces its keys and address. The name \
        \(hub) and the rules that use it stay.
        """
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
    static func errorAddressTaken(_ address: String, _ peer: String) -> String {
        "\(address) is used by \(peer). Pick a free address."
    }
    static let errorPoolFull = "No free address is left. Ask an admin to free one."
    static let errorAdminOnly = "Only an admin can make this change."
    static let errorNotAPeer =
        "The server doesn't know this device at its address. Import a new bundle."
    static func errorServerInvalid(_ message: String) -> String {
        "The server refused this: \(message)"
    }

    // The exit route sheet
    public static let exitPickerTitle = "Choose Exit Route"
    public static let exitPickerIntro = "How this device reaches the server"
    public static let exitRealityDescription = "Straight to the server over port 443. Fastest."
    public static let exitCdnDescription = "Through Cloudflare when the server is blocked. Slower."
    public static let exitNotSetUp = "Not set up on the server yet."
    public static let exitPickerNote = "Changing the exit reconnects the tunnel for a few seconds."
    static func useExit(_ exit: String) -> String { "Use \(exit)" }
    public static let cancel = "Cancel"

    // Change my address
    public static let addressOptions = "More options for my address"
    static let changeMyAddress = "Change My Address…"
    static let changeMyAddressNotUp = "Change My Address (Once the Tunnel Is Up)"
    static let changeMyAddressInternet = "Change My Address (Not in the Internet Profile)"
    public static let addressChangeTitle = "Change My Address"
    static func addressChangeNow(_ address: String) -> String {
        "Now \(address). Peers reach this device at the new address within a minute."
    }
    public static let newAddress = "New address"
    public static let newAddressHint = "Free addresses come from the server's pool."
    public static let addressChangeRestarts = "The tunnel restarts with the new address."
    public static let changeAddress = "Change Address"
    public static let addressChanging = "Changing the address…"
    static let addressNotANumber = "Enter a number from 2 to 254."
    static func addressIsCurrent(_ address: String) -> String {
        "This device has \(address) now. Pick another address."
    }
    static let addressChangeUnknown =
        "\(product) can't tell whether the address changed. Check My address on Status."

    // Peers and services
    static let lineSeparator = " · "
    static let nameSeparator = ", "
    static let kindNode = "Node"
    static let kindPhone = "Phone"
    static let kindAndroidPhone = "Android phone"
    static let presenceOnline = "Online"
    static func presenceOnlineSeen(_ ago: String) -> String { "Online · seen \(ago)" }
    static func presenceLastSeen(_ ago: String) -> String { "Last seen \(ago)" }
    static let presenceNeverSeen = "Never seen"
    /// A device whose hub does not answer, and that no other hub has online.
    static let presenceUnknown = "Unknown"
    /// A peer whose traffic goes over the LAN now, and not through the hub.
    static let peerLocal = "Local network"
    static func agoSeconds(_ count: Int64) -> String { "\(count) s ago" }
    static func agoMinutes(_ count: Int64) -> String { "\(count) min ago" }
    static func agoHours(_ count: Int64) -> String { "\(count) h ago" }
    static let subnetsOne = "1 subnet"
    static func subnetsMany(_ count: Int) -> String { "\(count) subnets" }
    static let servicesOne = "1 service"
    static func servicesMany(_ count: Int) -> String { "\(count) services" }
    static let transportTcp = "TCP"
    static let transportUdp = "UDP"
    static func servicePort(_ transport: String, _ port: UInt32) -> String {
        "\(transport) \(port)"
    }
    static let reachReachable = "Reachable"
    static let reachUnreachable = "Not reachable"
    static let reachChecking = "Checking…"
    static let reachNotChecked = "Not checked"
    static func noAnswerAt(_ time: String) -> String { "No answer at \(time)" }
    public static let actionCopy = "Copy"
    public static let actionOpen = "Open in Browser"
    static let actionCheckAgain = "Check Again"
    static func copyEndpoint(_ endpoint: String) -> String { "Copy \(endpoint)" }
    static func openServiceName(_ name: String) -> String { "Open \(name) in browser" }
    static func checkAgainName(_ name: String) -> String { "Check \(name) again" }
    static func copiedEndpoint(_ endpoint: String) -> String { "Copied \(endpoint)" }
    static func openFailed(_ link: String) -> String { "Couldn't open \(link)." }
    public static let refresh = "Refresh"
    static let lanOffTitle = "Not connected"
    static let lanOffBody = "Peers and their services show while \(product) is connected."
    static let lanWaitingBody = "Peers and their services show once the tunnel is up."
    static let lanDownBody = "The VPN is down. Peers and their services show once it is back."
    static let lanInternetTitle = "LAN features are off in the Internet profile"
    static let lanInternetBody = """
        This profile sends only internet traffic through \(product), so peers and their \
        services can't be reached. Full gives you both; LAN gives you peers only.
        """
    public static let switchToLan = "Switch to LAN"
    static let lanFailedTitle = "Couldn't load peers"
    static let lanLoading = "Loading peers…"
    public static let searchPeers = "Search peers"
    public static let clearSearch = "Clear search"
    public static let peersListName = "Peers list"
    static func peersCount(_ peers: String, _ online: String) -> String { "\(peers) · \(online)" }
    static let peersOne = "1 peer"
    static func peersMany(_ count: Int) -> String { "\(count) peers" }
    static func onlineCount(_ count: Int) -> String { "\(count) online" }
    public static let peersEmptyTitle = "No other peers yet"
    public static let peersEmptyBody = "When your admin adds a device, it shows up here."
    static func peersNoMatch(_ query: String) -> String { "No peers match \(query)." }
    public static let peerAddress = "Address"
    public static let peerPath = "Path"
    static let peerPathLocal = "Local network, encrypted"
    static func peerPathHub(_ hub: String) -> String { "Through \(hub)" }
    /// A page's subnets, on `hub` where several hubs list peers.
    static func publishedSubnets(_ count: Int, _ hub: String?) -> String {
        if let hub {
            onHub(count == 1 ? "Published Subnet" : "Published Subnets", hub)
        } else {
            count == 1 ? "Published subnet" : "Published subnets"
        }
    }
    static func subnetHint(_ peer: String) -> String {
        "Devices on \(peer)'s network, reached through \(peer)"
    }
    public static let peerServices = "Services"
    static func noServicesAnnounced(_ peer: String) -> String { "\(peer) announces no services." }
    public static let phoneNote = """
        This phone runs the sing-box app. It reaches every device, and peers reach it while it \
        is online. It doesn't announce services.
        """
    static func peerGone(_ peer: String) -> String {
        """
        \(peer) is no longer on the peers list. An admin may have changed its address or \
        removed it.
        """
    }
    /// `peerGone` on a device with several hubs.
    static func peerGoneOrHub(_ peer: String) -> String {
        """
        \(peer) is no longer on the peers list. Its hub may be disconnected, or an admin may \
        have changed its address or removed it.
        """
    }
    public static let servicesListName = "Services list"
    public static let servicesFilterName = "Show"
    static func filterAll(_ count: Int) -> String { "All · \(count)" }
    static func filterReachable(_ count: Int) -> String { "Reachable · \(count)" }
    static func serviceGroupHeading(_ peer: String, _ address: String) -> String {
        "\(peer) · \(address)"
    }
    public static let servicesEmptyTitle = "No services yet"
    public static let servicesEmptyBody = """
        When a peer announces a service, like a file share or remote desktop, it shows up here \
        with its port.
        """
    public static let noneReachable = "No service answered the last check."

    // This device's services
    public static let localServicesTitle = "This Device's Services"
    static func localServicesLink(_ announced: Int) -> String {
        "This device's services · \(announced) announced"
    }
    static let localServicesLinkLoading = "This device's services"
    public static let localServicesIntro = """
        Peers see the services you announce, with their ports. \(product) checks that each one \
        answers.
        """
    public static let localServicesHint = """
        Switch on: peers can see and use the service. Switch off: it stays on this device but is \
        hidden from peers.
        """
    public static let localServicesEmpty = """
        No services on this device yet. Add one, like a file share or a game server, so peers \
        can find it.
        """
    public static let localServicesFailedTitle = "Couldn't load this device's services"
    public static let announceFromDevice = "Announce a Service from This Device"
    static let announcedToPeers = "Announced to peers"
    static let notAnnounced = "Not announced"
    static func announceSwitchName(_ name: String) -> String { "Announce \(name) to peers" }
    static func serviceOptions(_ name: String) -> String { "More options for \(name)" }
    public static let addService = "Add Service…"
    public static let editService = "Edit…"
    public static let removeService = "Remove"
    static let addServiceTitle = "Add a Service"
    static func editServiceTitle(_ name: String) -> String { "Edit \(name)" }
    public static let serviceNameLabel = "Name"
    public static let serviceNamePlaceholder = "File share"
    public static let serviceProtocolLabel = "Protocol"
    public static let servicePortLabel = "Port"
    static let add = "Add"
    static let save = "Save"
    static let serviceNameEmpty = "Enter a name."
    static func serviceNameTooLong(_ count: Int) -> String { "Use at most \(count) characters." }
    static let serviceNameControl = "The name can't hold tabs or line breaks."
    static let servicePortInvalid = "Enter a port from 1 to 65535."
    static func serviceDuplicate(_ endpoint: String) -> String {
        "\(endpoint) is already on this list."
    }
    static func servicesFull(_ count: Int) -> String {
        "A device can announce at most \(count) services."
    }

    // Routing rules
    static let listAlways = "Always via VPN"
    static let listNever = "Never via VPN"
    static func rulesLineConnected(_ profile: String) -> String {
        "Connected in \(profile). Always rules use the VPN; never rules go direct."
    }
    static let rulesLineConnecting =
        "Connecting. Always rules keep using the VPN; never rules take effect once connected."
    static let rulesLineOff =
        "Off. Always rules still use the VPN. Never rules take effect when you connect."
    static let rulesLineDown = "VPN down. Always rules go direct until the tunnel is back."
    public static let rulesFilterName = "Show rules"
    static func rulesFilterAll(_ count: Int) -> String { "All · \(count)" }
    static func rulesFilterAlways(_ count: Int) -> String { "Always · \(count)" }
    static func rulesFilterNever(_ count: Int) -> String { "Never · \(count)" }
    public static let rulesListName = "Rules, most specific first"
    public static let rulesMore = "More rule options"
    public static let importRulesMenu = "Import Rules…"
    public static let exportRulesMenu = "Export Rules…"
    public static let addRule = "Add Rule"
    public static let rulesEmptyTitle = "No rules yet"
    public static let rulesEmptyBody = """
        Add a domain or address that should always use the VPN, even while \(product) is off. \
        Or add one that should never use it.
        """
    public static let rulesFilteredEmpty = "No rules in this list."
    static let rulesAppsEmpty = "No app rules yet."
    public static let rulesFailedTitle = "Rules can't be read"
    static let ruleTagAlways = "Always"
    static let ruleTagNever = "Never"
    static let ruleKindSuffix = "And subdomains"
    static let ruleKindDomain = "This domain only"
    static let ruleKindAddress = "One address"
    static let ruleKindRange = "Address range"
    static let ruleKindApp = "Application"
    static let ruleKindPorts = "Ports"
    static func ruleOverrides(_ value: String) -> String { "overrides \(value)" }
    static func ruleOptions(_ value: String) -> String { "More options for \(value)" }
    public static let ruleEdit = "Edit…"
    static func ruleMoveTo(_ list: String) -> String { "Move to \(list)" }
    static func ruleRemove(_ value: String) -> String { "Remove \(value)" }
    static func editRuleTitle(_ value: String) -> String { "Edit \(value)" }
    public static let ruleValueLabel = "Domain, address, range or ports"
    public static let ruleValuePlaceholder = "example.com"
    public static let ruleMatchLabel = "Match"
    static let ruleMatchSubdomains = "This domain and its subdomains"
    static let ruleMatchExact = "This domain only"
    public static let ruleListLabel = "Add to"
    static let ruleAddToAlways = "Always via VPN, even while \(product) is off"
    static let ruleAddToNever = "Never via VPN, even while connected"
    public static let rulesHint = """
        Such as example.com, 203.0.113.0/24, tcp/443 or udp/50000-65535. Domains match their \
        subdomains unless you pick this domain only.
        """
    public static let rulePortsNote =
        "Port rules cover public addresses only. Your LANs are not affected."
    static let ruleValueEmpty = "Enter a domain, an address, a range or ports."
    static func rulePortsInvalid(_ input: String) -> String {
        """
        \(input) isn't valid. Use tcp or udp and a port or a range of ports, such as tcp/443 or \
        udp/50000-65535.
        """
    }
    static func ruleAddressInvalid(_ input: String) -> String {
        "\(input) isn't a valid address. Use four numbers from 0 to 255, such as 203.0.113.7."
    }
    static func ruleRangeInvalid(_ input: String) -> String {
        """
        \(input) isn't a valid range. Use an address and a prefix length, such as \
        203.0.113.0/24.
        """
    }
    static func ruleHostBits(_ input: String, _ range: String) -> String {
        "\(input) doesn't start its range. Use \(range)."
    }
    static let ruleZeroPrefix = "A range of every address (/0) can't be a rule."
    static func ruleDomainNotAscii(_ input: String) -> String {
        "\(input) has letters outside ASCII. Use the name's xn-- form."
    }
    static func ruleDomainTooLong(_ input: String, _ count: Int) -> String {
        "\(input) is longer than \(count) characters."
    }
    static func ruleDomainInvalid(_ input: String) -> String {
        """
        \(input) isn't a valid domain. Each part between dots needs 1 to 63 letters, digits or \
        hyphens, with no hyphen at either end.
        """
    }
    static func ruleDomainNumeric(_ input: String) -> String {
        "\(input) isn't a valid domain: its last part is all digits."
    }
    static func ruleAlreadyInOther(_ value: String, _ list: String) -> String {
        """
        \(value) is already in \(list). A rule can be in one list only: edit it there, or \
        remove it first.
        """
    }
    static func ruleAlreadyInSame(_ value: String, _ list: String) -> String {
        "\(value) is already in \(list)."
    }
    static func errorRuleInvalid(_ reason: String) -> String { "This rule isn't valid: \(reason)." }
    static let errorRuleNotFound = "That rule is no longer in either list."
    static let errorServiceNotFound = "That service is no longer announced."
    static func importRulesTitle(_ file: String) -> String { "Import rules from \(file)?" }
    static let importNothingNew = "There are no new rules in this file."
    static let importNewOne = "1 new rule"
    static func importNewMany(_ count: UInt32) -> String { "\(count) new rules" }
    static func importAddedBoth(_ subject: String, _ always: UInt32, _ never: UInt32) -> String {
        "\(subject) will be added: \(always) to Always via VPN, \(never) to Never via VPN."
    }
    static func importAddedOne(_ subject: String, _ list: String) -> String {
        "\(subject) will be added to \(list)."
    }
    static let importSkippedOne = "1 line is skipped."
    static func importSkippedMany(_ count: Int) -> String { "\(count) lines are skipped." }
    public static let importShowSkipped = "Show Skipped Lines"
    static func importSkippedLine(_ line: UInt32, _ text: String, _ reason: String) -> String {
        "Line \(line): \(text), \(reason)"
    }
    static let importRulesOne = "Import 1 Rule"
    static func importRulesMany(_ count: UInt32) -> String { "Import \(count) Rules" }
    static func skipAlreadyIn(_ list: String) -> String { "already in \(list)" }
    static let skipAddress = "not a valid address"
    static func skipHostBits(_ network: String) -> String { "doesn't start its range (\(network))" }
    static let skipZeroPrefix = "a range of every address"
    static let skipDomain = "not a valid domain"
    static let skipPorts = "not valid ports"
    static let skipHeader = "not [always] or [never]"
    static let skipOutsideList = "not under [always] or [never]"
    static let skipInvalid = "not a valid rule"
    static let errorRulesFileUnreadable =
        "This file can't be read. Choose another copy of the rules file."
    static let errorRulesFileEmpty = "This file is empty."
    static let errorRulesFileTooLarge = "This file is too large to be a rules file."
    static let errorRulesNotSaved = "The rules file couldn't be saved. Pick another place."
    static let rulesImportedOne = "Added 1 rule."
    static func rulesImportedMany(_ count: UInt32) -> String { "Added \(count) rules." }
    static let rulesExported = "Rules exported."
    public static let rulesFileType = "\(product) rules"

    // Kept services (M3.1's levels) on Status
    public static let titleOffKeptOne = "Off · 1 service kept"
    static func titleOffKeptMany(_ count: UInt32) -> String { "Off · \(count) services kept" }
    static let subtitleOffKept = "Kept services still use the VPN"
    static let subtitleOffRulesKeptOne = "Always rules and 1 kept service still use the VPN"
    static func subtitleOffRulesKeptMany(_ count: UInt32) -> String {
        "Always rules and \(count) kept services still use the VPN"
    }
    static let keptServicesOne = "1 kept service"
    static func keptServicesMany(_ count: UInt32) -> String { "\(count) kept services" }
    static let keptWhileOffOne = "1 service kept while off"
    static func keptWhileOffMany(_ count: UInt32) -> String { "\(count) services kept while off" }
    static let keptInInternetOne = "1 service kept in the Internet profile"
    static func keptInInternetMany(_ count: UInt32) -> String {
        "\(count) services kept in the Internet profile"
    }
    public static let servicesLink = "Services"
    public static let showServices = "Show Services"

    // Service access levels
    static let levelLan = "Follows the Profile"
    static let levelInternet = "Also in the Internet Profile"
    static let levelFull = "Always, Even While \(product) Is Off"
    static let levelPeerLan = "Follows their profile"
    static let levelPeerInternet = "Also in their Internet profile"
    static let levelPeerFull = "Always, even while their \(product) is off"
    static let levelWordLan = "follows the profile"
    static let levelWordInternet = "also in the Internet profile"
    static let levelWordFull = "always, even while \(product) is off"
    static func accessLine(_ level: String) -> String { "Access: \(level)" }
    static func accessLineSetByYou(_ line: String) -> String { "\(line) · set by you" }
    static func levelDefaultChoice(_ peer: String, _ level: String) -> String {
        "\(peer)'s Choice: \(level)"
    }
    public static let accessMenuHeading = "Access on This Device"
    public static let levelDialogLabel = "Access for peers"
    public static let levelDialogHint = "Each peer can change this for itself."
    static func serviceMore(_ name: String) -> String { "More for \(name)" }
    static let serviceKept = "Kept reachable"
    static let serviceNotWhileOff = "Not while \(product) is off"
    static let serviceNotInProfile = "Not in this profile"
    static let savedListOff =
        "Off. Only services set to always, even while \(product) is off, are reachable now."
    static let savedListInternet = """
        Internet profile. Only services set to also in the Internet profile, or always, are \
        reachable now.
        """
    static func savedListAsOf(_ note: String, _ time: String) -> String {
        "\(note) List as of \(time)."
    }

    // App rules
    static let ruleAppInvalid = "That isn't a valid app. Choose the app again."
    static let appNotFound = "not found on this Mac"
    static func appRuleLine(_ detail: String) -> String { "App · \(detail)" }
    static let appNotEnforceable = "Rules can't be applied to this app on this Mac"
    static func rulesFilterApps(_ count: Int) -> String { "Apps · \(count)" }
    public static let appsBestEffort = """
        App rules are best-effort on macOS. \(product) looks up which app owns each \
        connection, so a short burst can miss its rule. Rules can't single out Safari, or web \
        pages that other apps show through it.
        """
    public static let appsNotYet = "App rules are saved, but this device does not apply them yet."
    public static let addRuleDomain = "Domain or Address…"
    public static let addRuleApp = "App…"
    public static let appPickerTitle = "Add an App Rule"
    public static let appSearchLabel = "Search apps"
    public static let appsOnDevice = "Apps on this Mac"
    public static let appBrowse = "Browse…"
    public static let appBrowsePrompt = "Choose"
    public static let appsLoading = "Finding apps…"
    public static let appsNoneFound = "No apps found"
    static func appChosen(_ name: String) -> String { "\(name) chosen" }
    static func addApp(_ name: String) -> String { "Add \(name)" }
    public static let appNoneChosen = "Choose an app from the list, or browse for it."
    static func appNoMatch(_ query: String) -> String { "No app matches \"\(query)\"" }
    public static let appNoMatchHint = """
        Apps outside the Applications folders and not running now are not listed. Browse for \
        the app instead.
        """
    static func appRunningLine(_ path: String) -> String { "Running · \(path)" }
    static let appSafariNote = "Rules can't be applied to Safari on this Mac"
    static func appInList(_ list: String) -> String { "In \(list)" }
    static let skipApp = "not a valid app"
    static let skipAdapter = "not a valid adapter"
    static let skipAdapterLine = "not a valid adapter rule"

    // Network adapters (M3.3) on Status and their page
    public static let networkLabel = "Network"
    static let networkNone = "No adapter can reach the network"
    static let networkReady = "Ready for when you connect"
    static let networkCarriesBoth = "Carries the tunnel and direct traffic"
    static let networkCarriesTunnel = "Carries the tunnel"
    static let networkCarriesDirect = "Carries direct traffic"
    static func networkSplit(_ tunnel: String, _ direct: String) -> String {
        "Tunnel on \(tunnel), direct traffic on \(direct)"
    }
    static func networkPreferredSkipped(_ name: String, _ why: String) -> String {
        "\(name) is preferred, but \(why)"
    }
    static let preferredFailing = "the server did not answer through it"
    static let preferredLinkDown = "it has no cable or network"
    static let preferredNoAddress = "it has no address yet"
    static let preferredNoRoute = "it has no internet route"
    static let preferredUnusable = "it can't be used now"
    public static let adaptersButton = "Adapters"
    public static let showAdapters = "Show Network Adapters"
    public static let adaptersTitle = "Network Adapters"
    public static let adaptersMenu = "Network Adapters"
    static let adaptersIntro = """
        \(product) tries these in order. The first one that works carries the tunnel and direct \
        traffic.
        """
    static let adapterRulesExact = "\(product) keeps its traffic on the adapter these rules choose."
    static let adapterRulesBestEffort = """
        \(product) keeps its own connections on the adapter these rules choose. macOS may still \
        send some traffic another way.
        """
    static let adapterRulesNotYet = """
        Rules are saved, but this device does not apply them yet. They take effect after an \
        update that adds adapter support here.
        """
    static let adapterRulesBestEffortShort = "Adapter rules are best-effort on this Mac"
    static let adapterRulesNotYetShort = "Adapter rules are saved, not applied yet"
    static let adaptersEmptyTitle = "No adapters found"
    static let adaptersEmptyBody = """
        This device does not list its network adapters to \(product) yet. Rules imported from a \
        rules file still show here.
        """
    public static let adapterListName = "Adapters, in the order \(product) tries them"
    static let adapterAutomatic = "Automatic"
    static let adapterPreferred = "Preferred"
    static let adapterNever = "Never"
    static func adapterPreferredPlace(_ place: String) -> String { "Preferred, \(place)" }
    static let adapterAbsent = "Not connected now"
    static let adapterReady = "Ready"
    static let adapterInUseBoth = "In use: tunnel and direct traffic"
    static let adapterInUseTunnel = "In use: tunnel"
    static let adapterInUseDirect = "In use: direct traffic"
    static let skippedLinkDown = "Skipped: no cable or network"
    static let skippedNoAddress = "Skipped: no address yet"
    static let skippedNoRoute = "Skipped: no internet route"
    static let skippedLoopback = "Skipped: loopback"
    static let skippedOwnTunnel = "Skipped: \(product)'s own tunnel"
    static let skippedTailscale = "Skipped: Tailscale. Choose Preferred to use it."
    static let skippedVpn = "Skipped: another VPN. Choose Preferred to use it."
    static let skippedVirtual = "Skipped: virtual adapter. Choose Preferred to use it."
    static let skippedNever = "Skipped: set to never"
    static let skippedFailing = "Passed over: the server did not answer through it"
    static let skippedOther = "Skipped"
    static func adapterRuleFor(_ name: String) -> String { "Rule for \(name)" }
    static func adapterMoved(_ name: String, _ place: String) -> String { "\(name): \(place)" }
    static func adapterGone(_ name: String) -> String { "\(name): rule cleared, no longer listed" }
    public static let moveUp = "Move Up"
    public static let moveDown = "Move Down"

    // Adapters for apps (v0.3 M4.2), on the Network Adapters page and around it
    public static let appAdaptersTitle = "Adapters for Apps"
    public static let appAdaptersIntro = """
        An app can prefer adapters of its own, such as Wi-Fi for one program. Everything else \
        keeps the device's order.
        """
    static let appAdaptersStanding = """
        While an app is listed here, \(product) handles all of this device's traffic, also while \
        it is off. It can be slower, and ping and IPv6 don't work.
        """
    public static let appAdaptersAdd = "Add App…"
    public static let appAdaptersChange = "Change Adapters…"
    public static let appAdaptersOfRule = "Adapters for This App…"
    public static let appAdaptersChoose = "Choose an App"
    public static let next = "Next"
    static let appAdaptersSave = "Save Changes"
    public static let appAdaptersAddOne = "Add Adapter"
    static let appAdaptersNone = "Choose at least one adapter."
    static let appAdaptersTakenLine = "Has its own adapters already"
    static let appAdaptersNotEnforceable = "This Mac can't choose an adapter for this app"
    static func appAdaptersTaken(_ app: String) -> String { "\(app) has its own adapters already." }
    static func appAdaptersBlocked(_ app: String) -> String {
        "This Mac can't choose an adapter for \(app)"
    }
    static let appUsesDeviceOrder = "Uses the device's order now"
    static let appAdapterNever = "Ready. Set to never for everything else"
    static let appAdapterVpn = "Another VPN"
    static let appAdapterVirtual = "Virtual adapter"
    static let appAdapterLinkDown = "No cable or network"
    static let appAdapterNoAddress = "No address yet"
    static let appAdapterNoRoute = "No internet route"
    static let appAdapterUnusable = "Can't be used now"
    static func appPrefers(_ adapters: [String]) -> String {
        "Prefers \(adapters.joined(separator: ", then "))"
    }
    static func appUses(_ adapter: String) -> String { "Uses \(adapter) now" }
    static func appAdapterIsAbsent(_ adapter: String) -> String { "\(adapter) isn't connected" }
    static func appAdapterIsDown(_ adapter: String) -> String {
        "\(adapter) has no cable or network"
    }
    static func appAdapterHasNoAddress(_ adapter: String) -> String {
        "\(adapter) has no address yet"
    }
    static func appAdapterHasNoRoute(_ adapter: String) -> String {
        "\(adapter) has no internet route"
    }
    static func appAdapterIsUnusable(_ adapter: String) -> String {
        "\(adapter) can't be used now"
    }
    static func appAdapterIsFailing(_ adapter: String) -> String {
        "\(adapter) is passed over for now: a connection failed through it"
    }
    static func appHubsBlocked(_ hubs: [String], _ adapter: String) -> String {
        let names = joinNames(hubs)
        let (verb, them) = hubs.count == 1 ? ("doesn't", names) : ("don't", "them")
        return """
            \(names) \(verb) answer through \(adapter), so connections through \(them) use the \
            next adapter
            """
    }
    static func appAdaptersMore(_ app: String) -> String { "More for \(app)" }
    static func appAdaptersRemove(_ app: String) -> String { "Remove \(app)" }
    static func appAdaptersFor(_ app: String) -> String { "Adapters for \(app)" }
    static func appAdaptersOrder(_ app: String) -> String {
        "Tried in this order. While none works, \(app) follows the device's order."
    }
    static func appAdaptersList(_ app: String) -> String {
        "Adapters for \(app), first one first"
    }
    static func appAdaptersLimit(_ count: Int) -> String {
        "An app can prefer \(count) adapters at most. Remove one to add another."
    }
    static func appAdapterMoveUp(_ adapter: String) -> String { "Move \(adapter) Up" }
    static func appAdapterMoveDown(_ adapter: String) -> String { "Move \(adapter) Down" }
    static func appAdapterRemove(_ adapter: String) -> String { "Remove \(adapter)" }
    static func appAdapterPlace(_ place: Int, _ count: Int) -> String { "\(place) of \(count)" }
    static func appAdapterMoved(_ adapter: String, _ place: String, _ count: Int) -> String {
        "\(adapter): \(place) of \(count)"
    }
    static func appAdapterRemoved(_ adapter: String) -> String { "\(adapter) removed" }
    static func appAdaptersKept(_ app: String, _ prefers: String) -> String {
        "\(app): \(prefers)"
    }
    static func appAdaptersCleared(_ app: String) -> String { "\(app) follows the device's order" }
    static func appAdaptersWarningTitle(_ app: String) -> String {
        "This changes more than \(app)"
    }
    static let appAdaptersWarningTitleImport = "This changes more than these apps"
    static let appAdaptersWarning = """
        While any app has its own adapters, \(product) handles all of this device's traffic, also \
        while it is off or in the LAN profile. Connections can be slower, and ping and IPv6 don't \
        work. A short connection can miss the choice.
        """
    static let appsHaveAdaptersOne = "1 app has its own adapters"
    static func appsHaveAdaptersMany(_ count: UInt32) -> String {
        "\(count) apps have their own adapters"
    }
    static let appAdaptersActiveOne = "1 app adapter active"
    static func appAdaptersActiveMany(_ count: UInt32) -> String {
        "\(count) app adapters active"
    }
    /// Status's title and the menu's line while off: "Off · 2 app adapters active".
    static func offWith(_ state: String, _ active: String) -> String { "\(state) · \(active)" }

    // Importing adapters
    static let importNoNewRules = "There are no new always or never rules in this file."
    static let importAdapters = "Import Adapters"
    static let importAdapterWaits =
        "An adapter this device doesn't have waits until it is connected."
    static func importAdaptersSet(_ what: String) -> String {
        "\(what.prefix(1).uppercased())\(what.dropFirst()) will be set."
    }
    static func importedAdapters(_ what: String) -> String { "Set \(what)." }
    /// "rules for 2 adapters", "the adapters of 1 app", or both joined.
    static func importAdaptersWhat(_ adapters: UInt32, _ apps: UInt32) -> String {
        let rules = adapters == 1 ? "a rule for 1 adapter" : "rules for \(adapters) adapters"
        let ofApps = apps == 1 ? "the adapters of 1 app" : "the adapters of \(apps) apps"
        if apps == 0 {
            return rules
        }
        return adapters == 0 ? ofApps : "\(rules) and \(ofApps)"
    }

    // Diagnostics (technical terms allowed, D018)
    public static let diagnosticsTitle = "Diagnostics"
    static let diagConnection = "Connection"
    static let diagSelection = "Profile and exit route"
    static let diagInterface = "WireGuard interface"
    static let diagHandshake = "Latest handshake"
    static let diagStream = "Stream"
    static let diagFramePort = "wgframe port"
    static let diagExit = "Exit route"
    static let diagRouterTun = "Router TUN"
    static let diagTransfer = "Transfer"
    static let diagCheckedAt = "Health checked at"
    static let diagHealth = "Health"
    static let diagNotChecked = "Not checked yet"
    static let diagOff = "Off"
    static let diagConnecting = "Connecting"
    static func diagConnected(_ since: String) -> String { "Connected since \(since)" }
    static func diagReconnecting(_ since: String) -> String { "Reconnecting since \(since)" }
    static func diagDown(_ since: String) -> String { "Down since \(since)" }
    static func diagWithCause(_ state: String, _ cause: String) -> String { "\(state) · \(cause)" }
    static let causeExit = "the exit route is being replaced"
    static let causeStream = "the stream got no reply"
    static let causeTunnel = "the WireGuard interface disappeared"
    static let causeNetwork = "the network changed or the Mac woke"
    static func diagSelectionValue(_ profile: String, _ exit: String) -> String {
        "\(profile) · \(exit)"
    }
    static let diagUp = "Up"
    static let diagDownState = "Down"
    static func diagUpMtu(_ mtu: UInt32) -> String { "Up, MTU \(mtu)" }
    static let diagNoHandshake = "None yet"
    static let streamFlowing = "Sending and receiving"
    static func streamSendOnly(_ since: String) -> String { "Sending, nothing back since \(since)" }
    static let streamIdle = "Idle, no traffic either way"
    static let streamClosed = "Closed"
    static let framePortAddress = "127.0.0.1:51821"
    static func portListening(_ port: String) -> String { "\(port) listening" }
    static func portNotListening(_ port: String) -> String { "\(port) not listening" }
    static func portInUseBy(_ port: String, _ program: String) -> String {
        "\(port) in use by \(program)"
    }
    static func portInUse(_ port: String) -> String { "\(port) in use by another program" }
    static func exitLastSuccess(_ at: String) -> String { "last success \(at)" }
    static let exitNoSuccess = "no success yet"
    static let exitFailureOne = "1 failure in a row"
    static func exitFailuresMany(_ count: UInt32) -> String { "\(count) failures in a row" }
    static func exitLatestFailure(_ failures: String, _ why: String) -> String {
        "\(failures), latest: \(why)"
    }
    static let failureRefused = "refused"
    static let failureTimeout = "timed out"
    static let failureTls = "TLS or REALITY handshake failed"
    static let failureAuth = "VLESS user refused"
    static let failureOther = "other error"
    static func diagParts(_ parts: [String]) -> String { parts.joined(separator: " · ") }
    static let restartsOne = "1 restart in 24 h"
    static func restartsMany(_ count: UInt32) -> String { "\(count) restarts in 24 h" }
    static func processRunning(_ restarts: String) -> String { "Running · \(restarts)" }
    static func processCrashLoop(_ restarts: String) -> String { "Crash loop · \(restarts)" }
    static let processStopped = "Stopped"
    static func transfer(_ received: String, _ sent: String) -> String {
        "\(received) received, \(sent) sent"
    }
    public static let exportDiagnostics = "Export Diagnostics…"
    public static let exportDiagnosticsNote =
        "Keys, UUIDs, tokens and the server's address are removed from the export."
    static let diagnosticsSaved = "Diagnostics saved"
    static let errorDiagnosticsNotSaved = "The diagnostics file couldn't be saved. Pick another place."

    // Settings
    public static let settingsLocalNetwork = "Local Network"
    public static let localNetworkSwitch = "Use the local network between devices"
    static let localNetworkNote =
        "Devices on the same network reach each other without the hub. The traffic stays encrypted."
    static let localNetworkPause =
        "Turning this off can pause traffic between them for a few seconds."
    static let localNetworkBlocked = "This device can't use the local network now"
    static let localNetworkNeedsNewerService =
        "Using the local network needs a newer \(product) service."
    static func hubLocalNetworkOff(_ hub: String) -> String { "\(hub) has this turned off" }
    static func hubLocalNetworkOffBody(_ hub: String) -> String {
        "Its devices reach each other through \(hub)."
    }
    static func hubTooOld(_ hub: String) -> String { "\(hub) needs a newer version" }
    static func hubTooOldBody(_ hub: String) -> String {
        "Until then its devices reach each other through \(hub)."
    }
    public static let settingsUpdates = "Updates"
    public static let settingsAbout = "About"
    public static let updatesAutomatic = "Install updates automatically"
    public static let updatesAutomaticNote =
        "New releases install in the background. Your connection stays up."
    public static let updatesInstalled = "Installed"
    public static let updatesLastChecked = "Last checked"
    public static let updatesResult = "Result"
    static let updatesNever = "Never"
    static func updatesRelease(_ version: String) -> String { "\(product) \(version)" }
    static func updatesOlderService(_ service: String, _ app: String) -> String {
        "The \(product) service is still \(service). This app is \(app)."
    }
    public static let updatesFooter = """
        Only releases signed by \(product) install. If a new version can't reach your hub, the \
        one you had comes back. Installing needs no password: the \(product) service does it.
        """
    public static let updatesCheckNow = "Check Now"
    static let updatesNeedNewerService = "Updates need a newer \(product) service."
    static let updatesUpToDate = "You have the newest release."
    static func updatesAvailable(_ latest: String) -> String {
        "\(product) \(latest) is out. Turn on automatic updates to install it."
    }
    static func updatesInstalling(_ version: String) -> String {
        "Installing \(product) \(version). Your connection stays up."
    }
    static func updatesInstalledAt(_ version: String, _ ago: String) -> String {
        "\(product) \(version) was installed \(ago)."
    }
    static func updatesRolledBack(_ version: String, _ installed: String) -> String {
        "\(product) \(version) couldn't reach your hub, so \(installed) came back. This device skips \(version)."
    }
    static let updatesFailed = "Couldn't check or install the update. \(product) tries again later."
    static let updatesRefused =
        "The newest release isn't signed by \(product), so nothing was installed."
    static let updatesNoBuild =
        "This copy of \(product) wasn't installed from a release package, so it doesn't update itself."
    static func aboutVersions(_ app: String, _ service: String) -> String {
        "Versions: app \(app) · service \(service)"
    }
    static func aboutAppVersion(_ app: String) -> String { "Version: app \(app)" }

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
        "This bundle is for a phone. Import it on \(name), and choose the bundle made for this computer here."
    }
    static let errorNotABundle =
        "This file isn't a \(product) bundle. Choose the .groupn file your admin sent."
    static let errorServiceNotRunning =
        "The \(product) service isn't running on this device, so the bundle can't be imported. Start the service, then try again."
    static let errorFileUnreadable = "This file can't be read. Choose another copy of the bundle."

    // Admin refusals
    static func errorNameTaken(_ name: String) -> String {
        "\(name) is taken. Pick another name."
    }
    /// `errorNameTaken` where the app knows which peer has the name, as its own or by hand.
    static func errorNameUsed(_ name: String, _ peer: String) -> String {
        name == peer
            ? "\(name) is already a peer. Pick another name."
            : "\(name) is used by \(peer). Pick another name."
    }
    static func errorPeerNotFound(_ name: String) -> String {
        "\(name) is no longer on the server's peers list."
    }
    static let errorKeyNotAdmin =
        "The server didn't accept this key. Choose a key on the admin list, or ask an admin to add yours."
    static let errorSignatureInvalid =
        "The server couldn't verify the signature. Try again, or choose another key."
    static let errorChallengeSpent =
        "The signing request ran out before the server got the signature. Try again."

    // Admin: unlock and hub
    public static let adminTitle = "Admin"
    public static let adminUnlockTitle = "Unlock Admin"
    public static let adminPeersTitle = "Admin · Peers"
    public static let adminBundlesTitle = "Admin · Bundles"
    public static let adminAuditTitle = "Admin · Audit Log"
    public static let adminUnlockIntro =
        "Admin changes need a signature from an SSH key on the server's admin list. \(product) asks your SSH agent to sign; the key never leaves this device."
    public static let adminKeyLabel = "Key"
    static func adminKeyTitle(_ name: String, _ kind: String) -> String { "\(name) · \(kind)" }
    static let adminSecurityKey = "Security key"
    static let adminSshKey = "SSH key"
    static let adminKindEd25519 = "ed25519"
    static let adminKindSk = "sk-ed25519"
    static func adminKeyTouch(_ fingerprint: String) -> String {
        "\(fingerprint) · Touch the key when it blinks"
    }
    static let adminTouchKey = "Touch the key when it blinks."
    public static let adminUnlockButton = "Unlock With This Key"
    static let adminNoKeys =
        "No keys found? Start your SSH agent, or add a key to it, then come back."
    static let adminNoAgent =
        "No SSH agent answered. Check that SSH_AUTH_SOCK names a running agent, add your key with ssh-add, then come back."
    static func adminNoUsableKeys(_ count: Int) -> String {
        count == 1
            ? "Your SSH agent has 1 key, but \(product) needs an ed25519 key or a security key."
            : "Your SSH agent has \(count) keys, but \(product) needs an ed25519 key or a security key."
    }
    public static let adminLookAgain = "Look Again"
    static let adminNeedsConnection =
        "Admin needs the VPN connected in LAN or Full, since the server answers only through the VPN."
    static let adminNeedsLan =
        "Admin needs the LAN, which the Internet profile turns off. Switch to LAN or Full."
    public static let adminUnavailableTitle = "Admin isn't available now"
    static func adminUnlockedAs(_ name: String) -> String {
        "Unlocked as \(name). Each change asks your key to sign."
    }
    public static let adminLock = "Lock"
    static let adminLocked = "Admin is locked. Unlock it again to make changes."
    static let adminLockedExpired = "Admin locked after 15 minutes. Unlock it again to go on."
    static let adminLockedDisconnected =
        "Admin locked when the VPN left LAN or Full. Unlock it again to go on."
    static let adminNotSigned =
        "Your SSH agent didn't sign the change, so nothing changed. Check that the key is still in the agent, then try again."
    public static let adminHubPeers = "Peers"
    static func adminHubPeersDetail(_ count: String) -> String {
        "Add, re-address or revoke · \(count)"
    }
    public static let adminHubBundles = "Bundles"
    public static let adminHubBundlesDetail = "Download a node bundle or a phone profile"
    public static let adminHubAudit = "Audit log"
    public static let adminHubAuditDetail = "Every admin change, who signed it, and the result"
    static func adminPeerCount(_ count: Int) -> String { "\(count) peers" }

    // Admin: peers and bundles
    static func adminPeerRowName(
        _ name: String, also: String? = nil, _ kind: String, _ detail: String
    ) -> String {
        [name, also, kind, detail].compactMap(\.self).joined(separator: nameSeparator)
    }
    public static let adminAddPeer = "Add Peer…"
    public static let adminAddPeerTitle = "Add a Peer"
    public static let adminPeerNameLabel = "Name"
    public static let adminPeerNamePlaceholder = "desk-02"
    public static let adminPeerNameHint = "Lowercase letters, digits and hyphens."
    public static let adminPeerKindLabel = "Kind"
    public static let adminPeerKindNodeHint = "Node: a computer running \(product)"
    public static let adminPeerKindPhoneHint = "Phone: the sing-box app"
    public static let adminAddressLabel = "Address"
    public static let adminSubnetsLabel = "Subnets it routes (optional)"
    public static let adminSubnetsPlaceholder = "192.168.50.0/24"
    public static let adminAddPeerNote =
        "Your key signs this change, and it is written to the audit log. Save the new peer's bundle next and send it to the device."
    public static let adminAddButton = "Add"
    static let adminNameInvalid = "Use lowercase letters, digits and inner hyphens, at most 63."
    static func adminSubnetInvalid(_ subnet: String) -> String {
        "\(subnet) isn't a network such as 192.168.50.0/24."
    }
    static func adminSubnetInOverlay(_ subnet: String) -> String {
        "\(subnet) overlaps the VPN's own addresses."
    }
    static func adminSubnetTwice(_ subnet: String) -> String { "\(subnet) is listed twice." }
    static func adminAddedSaveBundle(_ name: String) -> String {
        "Added \(name). Save its bundle and send it to the device."
    }
    public static let adminSaveBundle = "Save Bundle…"
    public static let adminMove = "Move to Another Address…"
    static func adminMoveTitle(_ name: String) -> String { "Move \(name)" }
    static func adminMoveIntro(_ name: String, _ address: String) -> String {
        "\(name) is at \(address) now. It needs a new bundle after the move."
    }
    public static let adminMoveButton = "Move"
    static let adminMoveSameAddress = "The peer is at this address already."
    static func adminMoved(_ name: String, _ address: String) -> String {
        "Moved \(name) to \(address)"
    }
    public static let adminRevoke = "Revoke…"
    static func adminRevokeTitle(_ name: String) -> String { "Revoke \(name)?" }
    static func adminRevokeBody(_ name: String) -> String {
        "\(name) loses access now. Its keys can't be restored; it would need a new bundle."
    }
    /// The confirmation's last sentence for a peer with names set by hand; all of them up to three,
    /// else how many.
    static func adminRevokeNames(_ names: [String]) -> String {
        switch names.count {
        case 1: "Its name \(names[0]) becomes free."
        case ...3: "Its names \(joinNames(names)) become free."
        default: "Its \(names.count) other names become free."
        }
    }

    // Admin: the names of a peer
    public static let adminNames = "Names…"
    static func adminNamesTitle(_ peer: String) -> String { "Names of \(peer)" }
    static func adminNamesIntro(_ hub: String, _ peer: String) -> String {
        "Peers on \(hub) reach \(peer) by these names too. Its own name stays."
    }
    static func adminNamesNone(_ peer: String) -> String { "\(peer) has only its own name." }
    public static let adminNamesField = "Another name"
    static func adminNamesCount(_ count: Int, _ most: Int) -> String { "\(count) of \(most)" }
    static func adminNamesLimit(_ most: Int) -> String {
        "A peer can have \(most) more names at most. Remove one to add another."
    }
    public static let adminNamesSave = "Save Names"
    static let adminNamesSaving = "Saving. Your key may ask you to confirm."
    static func adminNameReserved(_ name: String) -> String {
        "Programs look up \(name) by themselves, so no peer can have this name."
    }
    static func adminNameTwice(_ peer: String, _ name: String) -> String {
        "\(peer) already has the name \(name)."
    }
    /// Under a name in the list that another peer took since the sheet opened.
    static func adminNameLost(_ name: String, _ peer: String) -> String {
        name == peer
            ? "\(name) is a peer now. Remove it here to save the others."
            : "\(name) is used by \(peer) now. Remove it here to save the others."
    }
    /// What VoiceOver says once a name is in the list: "cloud added, 3 of 8".
    static func adminNameAdded(_ name: String, _ count: String) -> String {
        "\(name) added, \(count)"
    }
    static func adminNameRemove(_ name: String) -> String { "Remove \(name)" }
    static func adminNamesOldHub(_ hub: String) -> String {
        "\(hub) needs a newer version to give peers more names."
    }
    public static let adminSignsNote =
        "Your key signs this change when you confirm, and it is written to the audit log."
    static func adminRevokeButton(_ name: String) -> String { "Revoke \(name)" }
    static func adminRevoked(_ name: String) -> String { "Revoked \(name)" }
    static func adminPeerOptions(_ name: String) -> String { "More options for \(name)" }
    public static let adminBundlesIntro =
        "A node or an Android phone with GrouPN gets one .groupn bundle, which the phone can also scan as a code; a sing-box phone gets a profile for each profile and exit route. They hold the device's keys, so send them only to that device."
    static func adminBundleSaved(_ name: String) -> String { "Saved the bundle for \(name)" }
    public static let adminShowCode = "Show Code…"
    static func adminCodeTitle(_ name: String) -> String { "Scan this code on \(name)" }
    public static let adminCodeBody =
        "Open GrouPN on the phone and point its camera at the code. The code holds the phone's keys, so it closes by itself after 2 minutes."
    public static func adminCodeImage(_ name: String) -> String { "Bundle code for \(name)" }
    public static let adminCodeDone = "Done"
    static let adminBundleExists =
        "A file with that name is there already. Pick another folder; bundles never replace a file."
    static let adminBundleFailed = "Couldn't save the bundle. Check the folder, then try again."
    public static let adminChooseFolder = "Save Here"
    public static let dismiss = "Dismiss"

    // Admin: any peer's services
    public static let adminHubServices = "Services"
    public static let adminHubServicesDetail = "Edit any peer's services"
    public static let adminServicesTitle = "Admin · Services"
    static func adminPeerServicesTitle(_ name: String) -> String { "Admin · Services of \(name)" }
    public static let adminServicesIntro =
        "Pick a peer to change the services it announces. Your key signs each change, and it is written to the audit log."
    static func adminServicesNodeNote(_ name: String) -> String {
        "If \(name) runs \(product), its app announces its own services again and replaces changes made here within a minute. Change them on \(name) instead."
    }

    // Admin: server settings
    public static let adminHubSettings = "Server settings"
    public static let adminHubSettingsDetail = "REALITY SNI, CDN fallback"
    public static let adminSettingsTitle = "Admin · Server Settings"
    public static let adminSettingsIntro =
        "These settings change how every device reaches the server. Your key signs each change, and it is written to the audit log."
    public static let adminSettingsFailedTitle = "Couldn't read the server settings"
    public static let adminSniLabel = "REALITY SNI"
    public static let adminSniHint = "The real website that REALITY connections look like."
    public static let adminSniChangeButton = "Change SNI…"
    public static let adminSniTitle = "Change the REALITY SNI"
    static func adminSniNow(_ sni: String) -> String { "Now \(sni)." }
    public static let adminSniPlaceholder = "www.example.org"
    static let adminSniImpactCdn =
        "Every node and phone gets the new site. Nodes connected over REALITY lose the server until they read it over the CDN fallback or import a new bundle; phones need new profiles."
    static let adminSniImpactNoCdn =
        "Every node and phone gets the new site. The CDN fallback is off, so every node connected over REALITY loses the server until it imports a new bundle, and phones need new profiles."
    public static let adminSniButton = "Change SNI"
    static let adminSniSame = "The server uses this SNI already."
    static let adminDomainInvalid = "Enter a domain name such as www.example.org."
    static func adminSniChanged(_ sni: String) -> String { "Changed the SNI to \(sni)" }
    public static let adminCdnLabel = "CDN fallback"
    static let adminCdnOff = "Off"
    static func adminCdnPort(_ port: String) -> String { "Port \(port)" }
    static func adminCdnEdge(_ edge: String) -> String { "edge \(edge)" }
    static let adminCdnTurnOn = "Turn On…"
    static let adminCdnChange = "Change…"
    public static let adminCdnTurnOff = "Turn Off…"
    static let adminCdnOnTitle = "Turn On the CDN Fallback"
    static let adminCdnChangeTitle = "Change the CDN Fallback"
    static let adminCdnOnButton = "Turn On"
    public static let adminCdnDomainLabel = "Domain"
    public static let adminCdnDomainPlaceholder = "cdn.example.com"
    public static let adminCdnDomainHint = "The server's name, proxied by Cloudflare."
    public static let adminCdnPortLabel = "Origin port"
    public static let adminCdnPortLocked = "To move it to another port, turn it off first."
    public static let adminCdnEdgeLabel = "Edge (optional)"
    public static let adminCdnEdgeHint =
        "A Cloudflare address or name for devices to dial instead of the domain."
    static let adminEdgeInvalid = "Enter an IPv4 address or a domain name."
    public static let adminCdnImpact =
        "Devices use the new settings once they read them from the server. Turning it on leaves a root step on the server, which refuses other changes until it runs."
    public static let adminCdnOffTitle = "Turn off the CDN fallback?"
    public static let adminCdnOffBody =
        "Devices on the CDN fallback move to REALITY. If REALITY is blocked where they are, they lose the server."
    public static let adminCdnOffButton = "Turn Off CDN Fallback"
    static func adminCdnTurnedOn(_ domain: String) -> String {
        "Turned on the CDN fallback at \(domain)"
    }
    static func adminCdnChanged(_ domain: String) -> String {
        "Changed the CDN fallback to \(domain)"
    }
    static let adminCdnTurnedOff = "Turned off the CDN fallback"
    public static let adminRootStepTitle = "One step left on the server"
    public static let adminRootStepBody = "Run this on the server as root to finish the change."
    public static let adminCopyCommand = "Copy Command"

    // Admin: the audit log
    public static let auditEmpty = "No admin changes yet."
    public static let auditNote = "Times use this device's time zone."
    static func auditToday(_ time: String) -> String { "Today \(time)" }
    static func auditYesterday(_ time: String) -> String { "Yesterday \(time)" }
    static let auditTimeUnknown = "Time unknown"
    static func auditSignedBy(_ name: String) -> String { "signed by \(name)" }
    static let auditOutcomeDone = "done"
    static let auditOutcomeRefused = "refused"
    static func auditRefused(_ action: String) -> String { "\(action) refused" }
    static let auditUnlocked = "Unlocked admin"
    static let auditUnlock = "Unlock"
    static func auditAdded(_ name: String, _ address: String) -> String {
        "Added \(name) at \(address)"
    }
    static func auditAdd(_ name: String, _ address: String) -> String {
        "Add \(name) at \(address)"
    }
    static func auditRevoked(_ name: String) -> String { "Revoked \(name)" }
    static func auditRevoke(_ name: String) -> String { "Revoke \(name)" }
    static func auditMoved(_ name: String, _ address: String) -> String {
        "Moved \(name) to \(address)"
    }
    static func auditMove(_ name: String, _ address: String) -> String {
        "Move \(name) to \(address)"
    }
    static func auditExported(_ name: String) -> String { "Exported the bundle for \(name)" }
    static func auditExport(_ name: String) -> String { "Export the bundle for \(name)" }
    static func auditServicesChanged(_ name: String) -> String {
        "Changed the services of \(name)"
    }
    static func auditServicesChange(_ name: String) -> String { "Change the services of \(name)" }
    static func auditNamesChanged(_ name: String) -> String { "Changed the names of \(name)" }
    static func auditNamesChange(_ name: String) -> String { "Change the names of \(name)" }
    static let auditAppGroupn = "GrouPN"
    static let auditAppSingBox = "the sing-box app"
    static func auditAppSwitched(_ name: String, _ app: String) -> String {
        "Switched \(name) to \(app)"
    }
    static func auditAppSwitch(_ name: String, _ app: String) -> String {
        "Switch \(name) to \(app)"
    }
    static func auditSniChanged(_ sni: String) -> String { "Changed the REALITY SNI to \(sni)" }
    static func auditSniChange(_ sni: String) -> String { "Change the REALITY SNI to \(sni)" }
    static let auditCdnChanged = "Set up the CDN fallback"
    static let auditCdnChange = "Set up the CDN fallback"
    static let auditCdnRemoved = "Removed the CDN fallback"
    static let auditCdnRemove = "Remove the CDN fallback"
    static let auditUnknownAction = "An admin change this app doesn't know"
    static let auditReasonKeyNotAdmin = "key not on the admin list"
    static let auditReasonSignature = "signature not valid"
    static let auditReasonExpired = "signed too late"
    static let auditReasonUsed = "request already used"
    static let auditReasonUnknownChallenge = "request unknown"
    static let auditReasonNameTaken = "name taken"
    static let auditReasonAddressTaken = "address taken"
    static let auditReasonPeerNotFound = "peer not found"
    static let auditReasonPoolFull = "no free address"
    static let auditReasonInvalid = "not valid"
    static let auditReasonServerFailure = "server failure"
    static let auditReasonOther = "refused by the server"
}
