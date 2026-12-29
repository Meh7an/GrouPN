import MobileCore

/// What a change of network, or of the networks chosen, asks of the hubs.
enum NetworkStep {
    case hold, comeBack, stay
}

/// The extension's decisions about its hubs, as Android's `HubRun` makes them.
enum HubRun {
    /// "Use GrouPN on" covers every hub: they go off on a network that isn't chosen and come back on a
    /// chosen one. `waits` is whether the user left any on, `held` whether they are off for it.
    static func step(_ now: NetworkNow, _ choice: NetworkChoice, waits: Bool, held: Bool) -> NetworkStep {
        guard waits, now != .none else { return .stay }
        return switch (choice.allows(now), held) {
        case (false, false): .hold
        case (true, true): .comeBack
        default: .stay
        }
    }
}

/// What happened to a hub beside the selected one, whose own alerts are the VPN's.
enum HubChange {
    case down, back
    /// Turned off, removed or selected: an alert about it no longer says anything true.
    case gone
}

struct HubAlert: Equatable {
    var id: String
    var name: String
    var change: HubChange

    /// The title and text; `connected` is the selected hub's name while it is connected, and `rules`
    /// how many rules name the hub.
    func text(connected: String?, rules: Int) -> (title: String, body: String) {
        if change == .back {
            let body = switch rules {
            case 0: "Its LAN can be reached again."
            case 1: "1 rule uses \(name) again."
            default: "\(rules) rules use \(name) again."
            }
            return ("\(name) is back", body)
        }
        let stays = connected.map { "\($0) stays connected." }
        let skipped = switch rules {
        case 0: "GrouPN keeps trying."
        case 1: "1 rule that uses \(name) is skipped until it answers."
        default: "\(rules) rules that use \(name) are skipped until it answers."
        }
        return ("\(name) can't be reached", [stays, skipped].compactMap(\.self).joined(separator: " "))
    }
}

/// The alerts the VPN's status asks for: each outage is told once and ended once.
struct AlertWatch {
    enum VPNAlert: Equatable {
        case down, back, gone
    }

    private var selected: String?
    private var isDown = false
    /// The hubs told to be down, with the name each had then.
    private var down: [String: String] = [:]

    /// What to tell about the selected hub, which stands for the VPN. Selecting another one is no
    /// outage, nor the end of one.
    mutating func vpn(_ status: Status) -> VPNAlert? {
        let hub = status.hubs.first(where: \.selected)?.id
        defer { selected = hub }
        let wasDown = isDown
        switch status.connection {
        case .down: isDown = true
        case .connected, .off: isDown = false
        case .connecting, .reconnecting: break
        }
        if let selected, selected != hub { return .gone }
        return switch (wasDown, isDown, status.connection) {
        case (false, true, _): .down
        case (true, false, .connected): .back
        case (true, false, _): .gone
        default: nil
        }
    }

    /// What to tell about the hubs beside the selected one.
    mutating func others(_ hubs: [HubRecord]) -> [HubAlert] {
        let others = hubs.filter { !$0.selected }
        let gone = down.filter { id, _ in !others.contains { $0.id == id && $0.connection != .off } }
            .map { HubAlert(id: $0.key, name: $0.value, change: .gone) }
        for alert in gone { down[alert.id] = nil }
        return gone + others.compactMap { hub in
            switch hub.connection {
            case .down:
                down.updateValue(hub.name, forKey: hub.id) == nil
                    ? HubAlert(id: hub.id, name: hub.name, change: .down) : nil
            case .connected:
                down.removeValue(forKey: hub.id).map { _ in HubAlert(id: hub.id, name: hub.name, change: .back) }
            case .off, .connecting, .reconnecting: nil
            }
        }
    }
}
