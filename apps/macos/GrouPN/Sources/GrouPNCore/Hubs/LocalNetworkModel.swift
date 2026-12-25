import AgentContract
import Observation

/// A line under the local network switch: traffic goes on through the hub, so it is information,
/// not a fault.
public struct LocalNetworkNote: Sendable, Equatable, Identifiable {
    public var title: String
    public var body: String

    public var id: String { title }
}

/// Settings' Local Network tab (design/screens/ScreenLocalMacLinux.dc.html): the switch that
/// lets this Mac and others on one LAN reach each other without the hub, and why it is not used
/// where it is on. It follows the status stream, so it is current whenever the tab opens.
@MainActor
@Observable
public final class LocalNetworkModel {
    @ObservationIgnored private let gateway: any AgentGateway
    private var hubs: [HubStatus] = []
    /// The agent's switch; nil before its first status and from an older agent.
    private var enabled: Bool?
    /// The switch's new position while SetLanDirect runs.
    private var pending: Bool?

    /// The agent is older than revision 26, which has no switch for it.
    public private(set) var isNewerServiceNeeded = false
    /// Why the last change failed; nil after one that worked.
    public private(set) var error: String?

    public init(gateway: any AgentGateway) {
        self.gateway = gateway
    }

    /// Takes a status from the agent's stream.
    public func apply(_ status: AgentStatus) {
        hubs = status.hubs
        enabled = status.hasLanDirect ? status.lanDirect : nil
        isNewerServiceNeeded = !status.hasLanDirect
    }

    /// The agent has said how the switch stands.
    public var isLoaded: Bool {
        enabled != nil
    }

    public var newerServiceNote: String {
        Strings.localNetworkNeedsNewerService
    }

    public var isOn: Bool {
        pending ?? enabled ?? false
    }

    public var canToggle: Bool {
        isLoaded && pending == nil
    }

    /// The switch's text, with the pause that turning it off can cause while it is on.
    public var note: String {
        isOn
            ? [Strings.localNetworkNote, Strings.localNetworkPause].joined(separator: " ")
            : Strings.localNetworkNote
    }

    /// Why the local network is not used although it is on: what stops this Mac, once, then each
    /// hub that does not take part.
    public var notes: [LocalNetworkNote] {
        guard isOn else { return [] }
        let device =
            hubs.first(where: \.lanDirect.hasProblem)
            .map { LocalNetworkNote(title: Strings.localNetworkBlocked, body: $0.lanDirect.problem) }
        return [device].compactMap { $0 } + hubs.compactMap(Self.note)
    }

    /// The switch: lets the devices use the local network, or not.
    public func setOn(_ on: Bool) async {
        guard canToggle, on != isOn else { return }
        pending = on
        error = nil
        defer { pending = nil }
        do {
            switch try await gateway.setLanDirect(on).result {
            case .done: enabled = on
            case .error(let refusal): error = Names.describe(refusal)
            case nil: error = Strings.errorRefused
            }
        } catch {
            self.error = Names.describe(error)
        }
    }

    private static func note(_ hub: HubStatus) -> LocalNetworkNote? {
        switch hub.lanDirect.offer {
        case .turnedOff:
            LocalNetworkNote(
                title: Strings.hubLocalNetworkOff(hub.name),
                body: Strings.hubLocalNetworkOffBody(hub.name)
            )
        case .tooOld:
            LocalNetworkNote(
                title: Strings.hubTooOld(hub.name),
                body: Strings.hubTooOldBody(hub.name)
            )
        case .offered, .unspecified, .UNRECOGNIZED: nil
        }
    }
}
