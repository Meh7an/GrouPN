import AgentContract

/// A service row's level menu: the announced default, or one of this device's own.
public enum LevelChoice: Sendable, Hashable, Identifiable {
    case byDefault
    case level(AccessLevel)

    public var id: Self { self }

    /// The menu's choices, the default first.
    public static let all: [LevelChoice] = [.byDefault] + LevelText.levels.map(LevelChoice.level)

    /// The level a choice sets; nil clears this device's own.
    public var level: AccessLevel? {
        if case .level(let level) = self { level } else { nil }
    }
}

/// The wording of a service's access level, as the Windows app's `LevelText`. A level is never
/// named by a profile's name alone, which already means something else on Status.
public enum LevelText {
    /// The levels in order: the sheet's choices and the menu's after the default.
    public static let levels: [AccessLevel] = [.lan, .internet, .full]

    /// Unspecified reads as LAN, as the contract says.
    public static func known(_ level: AccessLevel) -> AccessLevel {
        level == .internet || level == .full ? level : .lan
    }

    /// "Follows the Profile", as a menu item.
    public static func choice(_ level: AccessLevel) -> String {
        switch known(level) {
        case .internet: Strings.levelInternet
        case .full: Strings.levelFull
        default: Strings.levelLan
        }
    }

    /// The announcing device's choice, for its own sheet: "Follows their profile".
    public static func peerChoice(_ level: AccessLevel) -> String {
        switch known(level) {
        case .internet: Strings.levelPeerInternet
        case .full: Strings.levelPeerFull
        default: Strings.levelPeerLan
        }
    }

    /// The level mid-sentence: "follows the profile".
    public static func word(_ level: AccessLevel) -> String {
        switch known(level) {
        case .internet: Strings.levelWordInternet
        case .full: Strings.levelWordFull
        default: Strings.levelWordLan
        }
    }

    /// "Access: follows the profile", with "· set by you" for an override, or with the hub it is
    /// for alone; `hub` is the selected hub's name where there are several.
    public static func accessLine(_ entry: ServiceEntry, hub: String?) -> String {
        let line = Strings.accessLine(word(entry.effectiveLevel))
        guard entry.hasLocalLevel else { return line }
        if entry.localLevelForProfile, let hub {
            return Strings.accessOnlyWhileSelected(line, hub)
        }
        return Strings.accessLineSetByYou(line)
    }

    /// The menu's first choice, in title case as macOS menu items are: "desk-01's Choice:
    /// Follows the Profile".
    public static func defaultChoice(_ entry: ServiceEntry) -> String {
        Strings.levelDefaultChoice(entry.peer, choice(entry.announcedLevel))
    }

    /// The menu's checked choice: the default unless this device set its own.
    public static func choiceOf(_ entry: ServiceEntry) -> LevelChoice {
        entry.hasLocalLevel ? .level(known(entry.localLevel)) : .byDefault
    }

    /// Whether a service at `level` is reachable now: in the Internet profile from Internet
    /// up, while off only at Full.
    public static func reaches(_ level: AccessLevel, off: Bool) -> Bool {
        off ? known(level) == .full : known(level) != .lan
    }
}
