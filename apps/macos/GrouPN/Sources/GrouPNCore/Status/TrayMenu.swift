/// One peer in the menu-bar menu: "nas-04 · Online · 10.66.0.24", which copies its address.
public struct TrayPeer: Sendable, Equatable {
    public var name: String
    public var address: String
    public var label: String

    public var canCopy: Bool {
        !address.isEmpty
    }
}

/// One peer's name in the menu-bar menu: "nas-04 · Online", which copies the name.
public struct TrayName: Sendable, Equatable {
    public var name: String
    public var label: String
}

/// The menu-bar menu's peers: the first `limit` in the Peers view's order, and "All 14 Peers…"
/// when there are more.
public struct TrayPeers: Sendable, Equatable {
    public static let limit = 10

    public var items: [TrayPeer]
    /// The names of the same peers; nil where no name works.
    public var names: [TrayName]?
    /// "All 14 Peers…" when the LAN holds more peers than the menu lists; else nil.
    public var moreLabel: String?

    public init(items: [TrayPeer] = [], names: [TrayName]? = nil, moreLabel: String? = nil) {
        self.items = items
        self.names = names
        self.moreLabel = moreLabel
    }
}

/// A profile or exit route in the menu's radio submenus.
public struct TrayChoice<Value: Sendable & Equatable>: Sendable, Equatable {
    public var value: Value
    public var title: String
    public var isChecked: Bool
    public var isEnabled: Bool
}

/// A hub in the menu's Hubs submenu: a dot while selected, a check while it is not off.
public struct TrayHub: Sendable, Equatable, Identifiable {
    public var id: String
    public var name: String
    public var isSelected: Bool
    public var isOn: Bool
}

/// The menu-bar item's right-click menu, with the Windows tray menu's items: the state line,
/// the hero's action, the Hubs submenu where there are several, the Profile and Exit Route
/// submenus, Copy My Address, Copy Peer Address, Copy Peer Name, Open GrouPN and Quit. Every item also lives in
/// the main window.
public struct TrayMenu: Sendable, Equatable {
    /// The menu's first line, disabled: "GrouPN · Connected in Full".
    public var stateLine: String
    public var heroLabel: String
    public var isHeroEnabled: Bool
    /// The Hubs submenu's hubs, by slot; empty with one hub, which has no submenu.
    public var hubs: [TrayHub]
    /// Whether the Hubs submenu takes a pick now.
    public var canChangeHubs: Bool
    public var profiles: [TrayChoice<Profile>]
    public var exits: [TrayChoice<Exit>]
    /// Whether the Profile and Exit Route submenus take a pick now.
    public var canSwitch: Bool
    public var copyLabel: String
    public var isCopyEnabled: Bool
    public var peers: TrayPeers
    public var quitLabel: String

    @MainActor
    public init(
        status: StatusModel,
        peers: TrayPeers,
        canChangeHubs: Bool,
        isReconnecting: Bool
    ) {
        let hasProfile = status.hasProfile
        stateLine = Strings.trayLine(Self.state(of: status))
        heroLabel = status.trayActionLabel
        isHeroEnabled = hasProfile && status.isReachable && !isReconnecting
        hubs = status.severalHubs.map { hub in
            TrayHub(
                id: hub.id,
                name: hub.name,
                isSelected: hub.selected,
                isOn: HubState(hub) != .off
            )
        }
        self.canChangeHubs = canChangeHubs && !isReconnecting
        profiles = Names.profiles.map { profile in
            TrayChoice(
                value: profile,
                title: Names.name(of: profile),
                isChecked: hasProfile && profile == status.profile,
                isEnabled: true
            )
        }
        exits = [Exit.reality, .cdn].map { exit in
            let usable = status.exits.contains(exit)
            return TrayChoice(
                value: exit,
                title: usable ? Names.name(of: exit) : Strings.menuExitNotSetUp(Names.name(of: exit)),
                isChecked: hasProfile && exit == status.exit,
                isEnabled: usable
            )
        }
        canSwitch = status.canSwitch && !isReconnecting
        copyLabel = status.address.map(Strings.menuCopyAddress) ?? Strings.copyMyAddress
        isCopyEnabled = status.address != nil && !isReconnecting
        self.peers = peers
        quitLabel = status.quitLabel
    }

    @MainActor
    private static func state(of status: StatusModel) -> String {
        guard status.isReachable else { return Strings.trayUnreachable }
        guard status.hasProfile else { return Strings.trayNotSetUp }
        let name = status.profile.map(Names.name(of:)) ?? ""
        if let hub = status.status.namedHub {
            return switch status.heroState {
            case .connected: Strings.trayHubConnected(hub, name)
            case .connecting: Strings.trayHubConnecting(hub, name)
            case .reconnecting: Strings.trayHubReconnecting(hub, name)
            case .down: Strings.trayDown
            case .off, .offRules: status.offText(Strings.hubNowOff(hub))
            }
        }
        switch status.heroState {
        case .connected: return Strings.trayConnected(name)
        case .connecting: return Strings.trayConnecting(name)
        case .reconnecting: return Strings.trayReconnecting(name)
        case .down: return Strings.trayDown
        case .off, .offRules: return status.offText(Strings.trayOff)
        }
    }
}
