import AgentContract
import Foundation
import Observation
import SwiftProtobuf

/// The Status view, the menu-bar mark and the popover, all read from one agent status. Every
/// value is derived from the latest status; nothing is changed ahead of the agent.
@MainActor
@Observable
public final class StatusModel {
    static let copiedNoticeTime = Duration.seconds(2)
    /// How long the stream may send with nothing back before the hero says the server stopped
    /// answering.
    static let staleAfter: TimeInterval = 15

    @ObservationIgnored private let gateway: any AgentGateway
    @ObservationIgnored private let clipboard: any Clipboard
    @ObservationIgnored private let delay: Delay
    @ObservationIgnored private let clock: StatusClock
    @ObservationIgnored public let adapterNames: AdapterNames
    @ObservationIgnored private var copies = 0
    @ObservationIgnored private var staleCheck: Task<Void, Never>?
    /// Counts the stale-stream checks that came due, so the values read from the clock are
    /// drawn again when the 15 s pass without a new status.
    private var staleChecks = 0

    /// The latest status from the agent's stream.
    public private(set) var status = AgentStatus()
    /// Whether the agent answers; false keeps the last status on screen.
    public private(set) var isReachable = false
    /// Why the last connect or disconnect was refused; nil when it was not.
    public private(set) var actionError: String?
    /// True for a moment after a copy, while the notice shows.
    public private(set) var isAddressCopied = false
    public private(set) var isNameCopied = false
    /// True while a connect or disconnect call is on its way.
    public private(set) var isActing = false
    /// True while a profile or exit route change is on its way.
    public private(set) var isSwitching = false
    /// Counts the switches answered or dropped. A picker the user moved keeps showing its own
    /// choice until it is drawn again, so pickers redraw when this changes.
    public private(set) var selectionShown = 0

    public init(
        gateway: any AgentGateway,
        clipboard: any Clipboard,
        delay: @escaping Delay = realDelay,
        clock: StatusClock = .system,
        adapterNames: AdapterNames = AdapterNames()
    ) {
        self.gateway = gateway
        self.clipboard = clipboard
        self.delay = delay
        self.clock = clock
        self.adapterNames = adapterNames
    }

    /// Takes a status from the agent's stream.
    public func apply(_ status: AgentStatus) {
        self.status = status
        isReachable = true
        scheduleStaleCheck()
    }

    /// Notes that the agent stopped answering; the last status stays on screen.
    public func setUnreachable() {
        isReachable = false
        staleCheck?.cancel()
    }

    // MARK: Health

    /// Whether a part the agent supervises keeps stopping: the Status banner and the tooltip's
    /// extra sentence.
    public var isCrashLoopBannerVisible: Bool {
        isReachable && status.hasHealth
            && status.health.processes.contains { entry in
                if case .crashLoop? = entry.health.state { true } else { false }
            }
    }

    /// Whether the server stopped answering the stream: the agent reconnects for that reason,
    /// or the stream has sent with nothing back for over 15 s. The hero then says Reconnecting.
    public var isStreamStale: Bool {
        switch status.connection.state {
        case .reconnecting(let back) where back.hasCause && back.cause == .stream:
            return true
        case .connected, .reconnecting:
            _ = staleChecks
            guard let since = sendOnlySince else { return false }
            return clock.now().timeIntervalSince(since) > Self.staleAfter
        default:
            return false
        }
    }

    /// When the stream last got a reply, while it only sends.
    private var sendOnlySince: Date? {
        guard status.hasHealth, status.health.hasTunnel,
            case .sendOnly(let only)? = status.health.tunnel.stream.state, only.hasSince
        else { return nil }
        return only.since.date
    }

    /// Draws the stale-stream values again once a send-only stream reaches 15 s, in case no
    /// new status arrives by then.
    private func scheduleStaleCheck() {
        staleCheck?.cancel()
        staleCheck = nil
        guard let since = sendOnlySince else { return }
        let remaining = Self.staleAfter - clock.now().timeIntervalSince(since)
        guard remaining >= 0 else { return }
        let delay = self.delay
        staleCheck = Task { [weak self] in
            try? await delay(.milliseconds(Int(remaining * 1000) + 1))
            guard !Task.isCancelled else { return }
            self?.staleChecks += 1
        }
    }

    // MARK: The hero

    public var heroState: HeroState {
        switch status.connection.state {
        case .connecting: .connecting
        case .connected: isStreamStale ? .reconnecting : .connected
        case .reconnecting: .reconnecting
        case .down: .down
        case .off, nil: isBusyWhileOff ? .offRules : .off
        }
    }

    /// Off but not idle: always rules or kept services still use the VPN, or apps have adapters
    /// of their own.
    private var isBusyWhileOff: Bool {
        status.rules.always > 0 || kept > 0 || status.activeAppAdapters > 0
    }

    /// Peer services the tunnel carries by pin where the profile would not route them.
    private var kept: UInt32 {
        status.servicesKept
    }

    public var heroAction: HeroAction {
        switch heroState {
        case .off, .offRules: .connect
        case .connecting: .cancel
        case .connected, .reconnecting, .down: .disconnect
        }
    }

    public var actionLabel: String {
        switch heroAction {
        case .connect: Strings.actionConnect
        case .cancel: Strings.actionCancel
        case .disconnect: Strings.actionDisconnect
        }
    }

    public var isOff: Bool {
        heroState == .off || heroState == .offRules
    }

    public var title: String {
        let rules = status.rules
        if let hub = status.namedHub {
            switch heroState {
            case .connected: return Strings.titleConnectedTo(hub)
            case .off, .offRules: return Strings.hubNowOff(hub)
            case .connecting, .reconnecting, .down: break
            }
        }
        switch heroState {
        case .offRules where appsNamedWhileOff != nil:
            return offText(Strings.titleOff)
        case .offRules where rules.always == 0:
            return plural(kept, Strings.titleOffKeptOne, Strings.titleOffKeptMany)
        case .offRules:
            return plural(rules.always, Strings.titleOffRulesOne, Strings.titleOffRulesMany)
        case .connecting: return Strings.titleConnecting
        case .connected: return Strings.titleConnected
        case .reconnecting: return Strings.titleReconnecting
        case .down: return rules.always > 0 ? Strings.titleDownBypassed : Strings.titleDown
        case .off: return Strings.titleOff
        }
    }

    public var subtitle: String {
        let name = profile.map(Names.name(of:)) ?? ""
        if isStreamStale {
            return Strings.subtitleNoReply(staleSince)
        }
        let others = otherHubs(.connected)
        if isOff && !others.isEmpty {
            return Strings.hubsStayConnected(others)
        }
        switch status.connection.state {
        case .connecting: return Strings.subtitleProfile(name)
        case .connected(let up): return Strings.subtitleConnected(name, when(up.since, up.hasSince))
        case .reconnecting(let back):
            return Strings.subtitleReconnecting(name, when(back.since, back.hasSince))
        case .down(let down):
            return Strings.subtitleDown(name, when(down.since, down.hasSince))
        case .off, nil:
            if status.rules.always == 0 && kept == 0 {
                return Strings.subtitleOff
            }
            if kept == 0 {
                return Strings.subtitleOffRules
            }
            if status.rules.always == 0 {
                return Strings.subtitleOffKept
            }
            return plural(kept, Strings.subtitleOffRulesKeptOne, Strings.subtitleOffRulesKeptMany)
        }
    }

    /// The last reply's time while the stream is stale: when it went send-only, else when the
    /// agent started reconnecting.
    private var staleSince: String {
        if let since = sendOnlySince {
            return clock.describe(since)
        }
        if case .reconnecting(let back)? = status.connection.state {
            return when(back.since, back.hasSince)
        }
        return ""
    }

    /// Connects while off, otherwise disconnects (which also cancels a connect).
    public func performHeroAction() async {
        actionError = nil
        isActing = true
        defer { isActing = false }
        do {
            let error: ResponseError? =
                if heroAction == .connect {
                    try await gateway.connect().responseError
                } else {
                    try await gateway.disconnect().responseError
                }
            actionError = error.map(Names.describe)
        } catch {
            actionError = Names.describe(error)
        }
    }

    // MARK: Profile and exit route

    /// Whether a profile is imported; false means first run.
    public var hasProfile: Bool {
        status.hasSelection
    }

    /// The profile in use, or the one to connect with while off.
    public var profile: Profile? {
        activeSelection?.profile ?? (status.hasSelection ? status.selection.profile : nil)
    }

    public var profilePickerName: String {
        isOff ? Strings.profilePickerOff : Strings.profilePicker
    }

    public var isConnectWithVisible: Bool {
        isOff
    }

    /// The label over the profile picker while off: "Connect with", naming the selected hub
    /// where there are several.
    public var connectWithLabel: String {
        status.namedHub.map(Strings.connectHubWith) ?? Strings.connectWith
    }

    public var isProfileHintVisible: Bool {
        heroState == .connecting || heroState == .reconnecting
    }

    public var exit: Exit {
        activeSelection?.exit ?? (status.hasSelection ? status.selection.exit : .reality)
    }

    public var exitName: String {
        Names.name(of: exit)
    }

    public var isExitRowVisible: Bool {
        [.connected, .connecting, .reconnecting].contains(heroState)
    }

    /// The exit routes this device can use.
    public var exits: [Exit] {
        status.exits
    }

    /// Whether a picker takes a change: off, up or down, with no switch already on its way.
    public var canSwitch: Bool {
        isReachable && hasProfile && !isSwitching && !isProfileHintVisible
    }

    /// Asks the agent for another profile. While up or down the tunnel restarts with it; while
    /// off it is the profile the next connect uses.
    public func selectProfile(_ profile: Profile) async {
        await switchTo(unchanged: profile == self.profile) { [gateway] () throws(AgentCallError) in
            try await gateway.setProfile(profile).responseError
        }
    }

    /// Asks the agent for another exit route, the same way as `selectProfile`.
    public func selectExit(_ exit: Exit) async {
        await switchTo(unchanged: exit == self.exit || !exits.contains(exit)) {
            [gateway] () throws(AgentCallError) in
            try await gateway.setExit(exit).responseError
        }
    }

    /// The exit route sheet's choices, starting at the route in use.
    public func makeExitPicker() -> ExitPicker {
        ExitPicker(offered: exits, current: exit)
    }

    /// Sends one switch and shows the agent's answer. Whatever the answer, every picker is then
    /// drawn again from the agent's selection, so one the user moved goes back after a refusal.
    private func switchTo(
        unchanged: Bool,
        _ call: () async throws(AgentCallError) -> ResponseError?
    ) async {
        defer { selectionShown += 1 }
        guard !unchanged, canSwitch else { return }
        isSwitching = true
        actionError = nil
        defer { isSwitching = false }
        do {
            actionError = try await call().map(Names.describe)
        } catch {
            actionError = Names.describe(error)
        }
    }

    // MARK: Address

    public var address: String? {
        status.hasAddress ? status.address : nil
    }

    public var isAddressRowVisible: Bool {
        address != nil && heroState != .down
    }

    public var addressLabel: String {
        status.namedHub.map(Strings.myAddressOn) ?? Strings.myAddress
    }

    public var addressNote: String? {
        isOff ? Strings.addressNoteOff : nil
    }

    /// Whether this device can move to another address now: connected in LAN or Full, with no
    /// switch on its way.
    public var canChangeAddress: Bool {
        isReachable && !isSwitching && address != nil && heroState == .connected
            && profile != .internet
    }

    /// The menu item, saying why it is off when it is.
    public var changeAddressLabel: String {
        if canChangeAddress {
            Strings.changeMyAddress
        } else if profile == .internet {
            Strings.changeMyAddressInternet
        } else {
            Strings.changeMyAddressNotUp
        }
    }

    /// The Change My Address sheet; nil when there is no address to change.
    public func makeAddressChange() -> AddressChange? {
        guard canChangeAddress, let address else { return nil }
        return AddressChange(gateway: gateway, current: address)
    }

    /// Copies the address and shows the notice for a moment.
    public func copyAddress() async {
        guard let address else { return }
        isAddressCopied = true
        isNameCopied = false
        await copy(address)
    }

    /// Copies the name others reach this device by, and shows the notice for a moment.
    public func copyName(_ name: String) async {
        isNameCopied = true
        isAddressCopied = false
        await copy(name)
    }

    private func copy(_ text: String) async {
        clipboard.setText(text)
        copies += 1
        let copy = copies
        try? await delay(Self.copiedNoticeTime)
        // A newer copy keeps the notice up for its own full time.
        if copy == copies {
            isAddressCopied = false
            isNameCopied = false
        }
    }

    // MARK: Hubs

    /// The Hubs row; nil with one hub.
    public var hubsSummary: HubsSummary? {
        let hubs = severalHubs
        guard !hubs.isEmpty else { return nil }
        let unreachable = otherHubs(.unreachable)
        return HubsSummary(
            count: Strings.hubsConnected(hubs.connectedCount, hubs.count),
            problem: unreachable.isEmpty
                ? nil : Strings.hubUnreachable(Strings.joinNames(unreachable))
        )
    }

    /// Every hub by slot; empty with one, so that nothing names it.
    var severalHubs: [HubStatus] {
        status.profiles.count > 1 ? status.hubs : []
    }

    /// The names of the hubs besides the selected one that are in `state`.
    private func otherHubs(_ state: HubState) -> [String] {
        severalHubs.filter { !$0.selected && HubState($0) == state }.map(\.name)
    }

    // MARK: Rules and banners

    public var rulesSummary: String {
        let rules = status.rules
        let always = rules.always > 0 ? Strings.alwaysViaVpn(rules.always) : nil
        let never = rules.never > 0 ? Strings.neverViaVpn(rules.never) : nil
        switch (always, never) {
        case let (always?, never?): return Strings.rulesSummary(always, never)
        case let (always?, nil): return always
        case let (nil, never?): return never
        case (nil, nil): return Strings.noRules
        }
    }

    public var isRulesRowVisible: Bool {
        isOff || heroState == .connected
    }

    /// "1 service kept while off", beside a link to Services.
    public var keptSummary: String {
        isOff
            ? plural(kept, Strings.keptWhileOffOne, Strings.keptWhileOffMany)
            : plural(kept, Strings.keptInInternetOne, Strings.keptInInternetMany)
    }

    public var isKeptRowVisible: Bool {
        kept > 0 && (isOff || heroState == .connected)
    }

    /// The Network row; nil while the agent lists no adapter, or before a profile.
    public var network: NetworkSummary? {
        guard hasProfile else { return nil }
        var summary = AdapterText.summarize(
            status.adapters,
            status.adapterEnforcement,
            names: adapterNames
        )
        let apps = status.activeAppAdapters
        if apps > 0 {
            summary?.apps = appsText(apps)
        }
        return summary
    }

    private func appsText(_ apps: UInt32) -> String {
        plural(apps, Strings.appsHaveAdaptersOne, Strings.appsHaveAdaptersMany)
    }

    /// How many apps with adapters of their own the texts name while off: none while always rules
    /// or kept services say already that GrouPN is not idle.
    private var appsNamedWhileOff: UInt32? {
        let apps = status.activeAppAdapters
        return isOff && status.rules.always == 0 && kept == 0 && apps > 0 ? apps : nil
    }

    /// `state` ("Off", "home is off") with the apps that have their own adapters, if they are
    /// named: "Off · 2 app adapters active".
    func offText(_ state: String) -> String {
        guard let apps = appsNamedWhileOff else { return state }
        let active = plural(apps, Strings.appAdaptersActiveOne, Strings.appAdaptersActiveMany)
        return Strings.offWith(state, active)
    }

    /// "2 apps have their own adapters.", the menu-bar item's last sentence while off.
    private var appsSentence: String? {
        appsNamedWhileOff.map { Strings.sentence(appsText($0)) }
    }

    /// Whether any of the hubs, address, exit route, rules and network rows shows.
    public var isInfoCardVisible: Bool {
        isAddressRowVisible || isExitRowVisible || isRulesRowVisible || network != nil
            || hubsSummary != nil
    }

    public var isDownBannerVisible: Bool {
        heroState == .down
    }

    // MARK: The route figure

    public var routes: [RouteLine] {
        let hero = heroState
        if hero == .connecting {
            return [RouteLine(.waiting, Strings.routeStarting)] + hubLanLines(nil)
        }
        let routes = status.routes
        let rules = status.rules
        let internet = routes.hasInternet ? routes.internet : nil
        let always = routes.hasAlways && rules.always > 0 ? routes.always : nil
        let never = routes.hasNever && rules.never > 0 ? routes.never : nil
        // Always rules that go through the tunnel with everything else need no line of their
        // own, and never rules matter only while the internet goes through it.
        let showAlways = always != nil && !(always == .through && internet == .through)
        let showNever = never != nil && internet == .through

        var lines: [RouteLine] = []
        if status.namedHub != nil {
            lines.append(contentsOf: hubLanLines(routes.hasLan ? routes.lan : nil))
        } else if routes.hasLan {
            lines.append(line(Strings.subjectLan, routes.lan, lan: true))
        }
        // Kept services ride the tunnel by pin where the profile would not route them.
        if kept > 0, isOff || hero == .connected {
            let subject = plural(kept, Strings.keptServicesOne, Strings.keptServicesMany)
            lines.append(line(subject, .through, lan: true))
        }
        if showAlways, let always {
            let subject = plural(rules.always, Strings.alwaysRulesOne, Strings.alwaysRulesMany)
            lines.append(line(subject, always, lan: false))
        }
        if let internet {
            let subject =
                if isOff {
                    showAlways || kept > 0 || !otherHubs(.connected).isEmpty
                        ? Strings.subjectEverythingElse : Strings.subjectEverything
                } else {
                    Strings.subjectInternet
                }
            let hub = internet == .through ? status.namedHub : nil
            lines.append(line(subject, internet, lan: false, hub: hub))
        }
        if showNever, let never {
            let subject = plural(rules.never, Strings.neverRulesOne, Strings.neverRulesMany)
            lines.append(line(subject, never, lan: false))
        }
        return lines
    }

    /// The LAN lines with several hubs: one for the LANs that get through, `selected` being the
    /// selected hub's route, then one for each that waits or can't be reached.
    private func hubLanLines(_ selected: Groupn_Agent_V1_RouteState?) -> [RouteLine] {
        guard let hub = status.namedHub else { return [] }
        var through = otherHubs(.connected)
        var rest: [RouteLine] = []
        if selected == .through {
            through.insert(hub, at: 0)
        } else if let selected {
            rest.append(line(Strings.subjectLan, selected, lan: true, hub: hub))
        }
        for name in otherHubs(.connecting) + otherHubs(.reconnecting) {
            rest.append(line(Strings.subjectLan, .waiting, lan: true, hub: name))
        }
        for name in otherHubs(.unreachable) {
            let label = Strings.routeLine(Strings.subjectLan, Strings.hubUnreachable(name))
            rest.append(RouteLine(.unreachable, label))
        }
        guard !through.isEmpty else { return rest }
        let label = Strings.routeLine(Strings.subjectLan, Strings.joinNames(through))
        return [RouteLine(.through, label)] + rest
    }

    /// The route figure's one accessible name, listing every route.
    public var routesName: String {
        Strings.routesName(routes.map(\.label))
    }

    // MARK: The menu bar

    public var trayMark: TrayMark {
        guard isReachable, hasProfile else { return .off }
        switch heroState {
        case .connected: return .connected
        case .connecting, .reconnecting: return .connecting
        case .down: return .down
        case .offRules: return .offRules
        // Another hub's LAN still uses the VPN, as always rules would.
        case .off: return otherHubs(.connected).isEmpty ? .off : .offRules
        }
    }

    /// The menu-bar item's spoken name and help: the design's tray tooltip.
    public var summary: String {
        guard isReachable else { return Strings.summaryUnreachable }
        guard hasProfile else { return Strings.summaryNotSetUp }
        if let hubs = hubSentences {
            return sentences(hubs)
        }
        let name = profile.map(Names.name(of:)) ?? ""
        let rules = status.rules
        let state: String
        let rulesText: String?
        switch status.connection.state {
        case .connected where isStreamStale:
            state = Strings.summaryReconnecting(name)
            rulesText = bothLists(rules)
        case .connected(let up):
            state = Strings.summaryConnected(name, when(up.since, up.hasSince))
            rulesText = bothLists(rules)
        case .connecting:
            state = Strings.summaryConnecting(name)
            rulesText = bothLists(rules)
        case .reconnecting:
            state = Strings.summaryReconnecting(name)
            rulesText = bothLists(rules)
        case .down:
            state = Strings.summaryDown
            rulesText = alwaysOnly(rules, Strings.summaryDownRulesOne, Strings.summaryDownRulesMany)
        case .off, nil:
            state = Strings.summaryOff
            rulesText =
                alwaysOnly(rules, Strings.summaryOffRulesOne, Strings.summaryOffRulesMany)
                ?? appsSentence
        }
        return sentences([state, rulesText])
    }

    private func sentences(_ texts: [String?]) -> String {
        (texts + [isCrashLoopBannerVisible ? Strings.crashLoop : nil])
            .compactMap { $0 }
            .joined(separator: " ")
    }

    /// The summary with several hubs: the selected one, then the others in one sentence, which
    /// leaves no room for the rules. Nil with one hub, or where the hubs change nothing: the VPN
    /// is down, or every hub is off, unless apps have adapters of their own then.
    private var hubSentences: [String]? {
        guard let hub = status.namedHub else { return nil }
        let connected = otherHubs(.connected)
        let unreachable = otherHubs(.unreachable)
        let name = profile.map(Names.name(of:)) ?? ""
        let state: String
        switch heroState {
        case .connected:
            let line = Strings.trayHubConnected(hub, name)
            if unreachable.isEmpty, case .connected(let up)? = status.connection.state, up.hasSince {
                state = Strings.summaryHubSince(line, clock.describe(up.since.date))
            } else {
                state = Strings.summaryHub(line)
            }
        case .connecting: state = Strings.summaryHub(Strings.trayHubConnecting(hub, name))
        case .reconnecting: state = Strings.summaryHub(Strings.trayHubReconnecting(hub, name))
        case .off, .offRules:
            state = Strings.summaryHub(Strings.hubNowOff(hub))
            if connected.isEmpty && unreachable.isEmpty {
                return appsSentence.map { [state, $0] }
            }
        case .down: return nil
        }
        let others =
            if !unreachable.isEmpty {
                Strings.sentence(Strings.hubUnreachable(Strings.joinNames(unreachable)))
            } else if isOff {
                Strings.sentence(Strings.hubsStayConnected(connected))
            } else {
                Strings.summaryHubsConnected(severalHubs.connectedCount, severalHubs.count)
            }
        return [state, others]
    }

    /// The menu's connect item, naming the hub it acts on where there are several.
    var trayActionLabel: String {
        guard let hub = status.namedHub else { return actionLabel }
        return switch heroAction {
        case .connect: Strings.connectHub(hub)
        case .disconnect: Strings.disconnectHub(hub)
        case .cancel: Strings.cancelHub(hub)
        }
    }

    /// Quit's label: the VPN keeps its state when the app quits, and says so while any hub uses
    /// it.
    public var quitLabel: String {
        let isOn = !isOff || severalHubs.contains { HubState($0) != .off }
        return isReachable && isOn ? Strings.quitVpnStaysOn : Strings.quit
    }

    // MARK: Helpers

    private var activeSelection: Groupn_Agent_V1_Selection? {
        status.activeSelection
    }

    /// One route's line; `hub` is named before what the route does.
    private func line(
        _ subject: String,
        _ route: Groupn_Agent_V1_RouteState,
        lan: Bool,
        hub: String? = nil
    ) -> RouteLine {
        let through =
            lan
            ? Strings.routeThroughVpn
            : Strings.routeThroughExit(exit == .cdn ? Strings.routeThroughCdn : Strings.exitReality)
        let (pattern, phrase): (RoutePattern, String) =
            switch route {
            case .through: (.through, through)
            case .waiting: (.waiting, Strings.routeWaiting)
            case .unreachable: (.unreachable, Strings.routeUnreachable)
            case .bypassed: (.bypassed, Strings.routeBypassed)
            default: (.direct, Strings.routeDirect)
            }
        let named = hub.map { Strings.routeOnHub($0, phrase) } ?? phrase
        return RouteLine(pattern, Strings.routeLine(subject, named))
    }

    /// A clock time for today, otherwise the day, in this device's time zone.
    private func when(_ at: Google_Protobuf_Timestamp, _ isSet: Bool) -> String {
        guard isSet else { return "" }
        return clock.describe(at.date)
    }

    private func bothLists(_ rules: Groupn_Agent_V1_RuleCounts) -> String? {
        let always =
            rules.always > 0
            ? plural(rules.always, Strings.alwaysRulesOne, Strings.alwaysRulesMany) : nil
        let never =
            rules.never > 0
            ? plural(rules.never, Strings.neverRulesOne, Strings.neverRulesMany) : nil
        let lists: String? =
            switch (always, never) {
            case let (always?, never?): Strings.summaryRulesPair(always, never)
            case (nil, nil): nil
            default: always ?? never
            }
        return lists.map(Strings.summaryRules)
    }

    /// The always rules' sentence while off or down; nil without always rules.
    private func alwaysOnly(
        _ rules: Groupn_Agent_V1_RuleCounts,
        _ one: String,
        _ many: (UInt32) -> String
    ) -> String? {
        rules.always > 0 ? plural(rules.always, one, many) : nil
    }

    private func plural(_ count: UInt32, _ one: String, _ many: (UInt32) -> String) -> String {
        count == 1 ? one : many(count)
    }
}

/// Status's Hubs row.
public struct HubsSummary: Sendable, Equatable {
    /// "2 of 3 connected".
    public var count: String
    /// The hubs besides the selected one that can't be reached.
    public var problem: String?
}

/// Formats the times the status shows: a clock time for today, otherwise the month and day.
public struct StatusClock: Sendable {
    public var now: @Sendable () -> Date
    public var timeZone: TimeZone
    public var locale: Locale

    public init(now: @escaping @Sendable () -> Date, timeZone: TimeZone, locale: Locale) {
        self.now = now
        self.timeZone = timeZone
        self.locale = locale
    }

    public static var system: StatusClock {
        StatusClock(now: { Date() }, timeZone: .autoupdatingCurrent, locale: .autoupdatingCurrent)
    }

    public func describe(_ date: Date) -> String {
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = timeZone
        if calendar.isDate(date, inSameDayAs: now()) {
            var style = Date.FormatStyle(date: .omitted, time: .shortened)
            style.timeZone = timeZone
            return date.formatted(style.locale(locale))
        }
        var style = Date.FormatStyle().month(.wide).day()
        style.timeZone = timeZone
        return date.formatted(style.locale(locale))
    }
}

extension AgentStatus {
    /// The selection the tunnel runs with while it is not off.
    var activeSelection: Groupn_Agent_V1_Selection? {
        switch connection.state {
        case .connecting(let state): state.selection
        case .connected(let state): state.selection
        case .reconnecting(let state): state.selection
        case .down(let state): state.selection
        case .off, nil: nil
        }
    }
}

extension Groupn_Agent_V1_ConnectResponse {
    var responseError: ResponseError? {
        if case .error(let error)? = result { error } else { nil }
    }
}

extension Groupn_Agent_V1_DisconnectResponse {
    var responseError: ResponseError? {
        if case .error(let error)? = result { error } else { nil }
    }
}

extension Groupn_Agent_V1_SetProfileResponse {
    var responseError: ResponseError? {
        if case .error(let error)? = result { error } else { nil }
    }
}

extension Groupn_Agent_V1_SetExitResponse {
    var responseError: ResponseError? {
        if case .error(let error)? = result { error } else { nil }
    }
}
