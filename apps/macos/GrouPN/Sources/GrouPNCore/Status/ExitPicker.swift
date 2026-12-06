import Observation

/// The exit route sheet (design/screens/ScreenRouting.dc.html): every route, the ones the
/// device cannot use yet shown off with the reason, and a button that names the choice.
@MainActor
@Observable
public final class ExitPicker {
    @ObservationIgnored private let offered: [Exit]

    /// The route in use when the sheet opened.
    public let current: Exit
    public var chosen: Exit

    public init(offered: [Exit], current: Exit) {
        self.offered = offered
        self.current = current
        chosen = current
    }

    public var isRealityOffered: Bool {
        offered.contains(.reality)
    }

    public var isCdnOffered: Bool {
        offered.contains(.cdn)
    }

    public var isCdnNoteVisible: Bool {
        !isCdnOffered
    }

    public var useLabel: String {
        Strings.useExit(Names.name(of: chosen))
    }

    /// Whether the button switches: a usable route other than the current one.
    public var canUse: Bool {
        chosen != current && offered.contains(chosen)
    }
}
