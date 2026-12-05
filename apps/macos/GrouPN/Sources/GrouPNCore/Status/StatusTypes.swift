/// The status hero's look, one per state the design draws.
public enum HeroState: Sendable, Equatable {
    case off
    /// Off, with always rules still using the VPN.
    case offRules
    case connecting
    case connected
    case reconnecting
    case down
}

/// What the hero control does; its label and glyph follow.
public enum HeroAction: Sendable, Equatable {
    case connect
    case disconnect
    /// Stops a connect in progress (the xmark glyph).
    case cancel
}

/// A route line's pattern: what each kind of traffic does now.
public enum RoutePattern: Sendable, Equatable {
    /// Solid, in the tunnel color.
    case through
    /// Dashed, grey.
    case direct
    /// Dotted, grey.
    case waiting
    /// Dotted, red.
    case unreachable
    /// Dashed, amber, with a square end.
    case bypassed
}

/// The menu-bar mark's five drawn states.
public enum TrayMark: Sendable, Equatable, CaseIterable {
    case off
    case offRules
    case connecting
    case connected
    case down
}

/// One line of the route figure.
public struct RouteLine: Sendable, Equatable, Hashable {
    public var pattern: RoutePattern
    public var label: String

    public init(_ pattern: RoutePattern, _ label: String) {
        self.pattern = pattern
        self.label = label
    }
}
