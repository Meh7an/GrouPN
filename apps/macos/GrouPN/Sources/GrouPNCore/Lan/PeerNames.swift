import AgentContract
import Foundation

typealias PeerNameList = Groupn_Agent_V1_PeerNameList
typealias PeerNameEntry = Groupn_Agent_V1_PeerNameEntry

/// A name on a peer's page.
public struct PeerNameRow: Sendable, Equatable, Identifiable {
    /// What shows and is copied: the shortest form that leads to the device.
    public var name: String
    /// The form that leads to the device whatever else has the short name.
    public var fullName: String
    /// "Its own name", "Its name on office", "Set by hand", or why the full name shows.
    public var note: String

    public var id: String { name }

    /// "Copy bank".
    public var copyName: String {
        Strings.copyPeerName(name)
    }

    public var optionsName: String {
        Strings.peerNameOptions(name)
    }
}

/// The Names part of a peer's page.
public struct PeerNamesPart: Sendable, Equatable {
    /// What they are for and, with several addresses, where they lead.
    public var intro: String
    public var rows: [PeerNameRow]
    /// When the full name is needed; nil where only full names show.
    public var clash: String?
}

/// The names a device is reached by (design/screens/ScreenPeerNames.dc.html), from the agent's
/// list of them: which ones a device has, the form that shows and is copied, and what stands under
/// each. A name that does not answer now is left out everywhere.
struct PeerNames {
    /// How many names set by hand a row shows before "6 more".
    private static let rowNames = 2

    private let list: PeerNameList

    /// Nil where no name works.
    init?(_ list: PeerNameList?) {
        guard let list, list.support == .short || list.support == .fullOnly else { return nil }
        self.list = list
    }

    /// The line under a row's state for its names: "Also bank, files", or "Also cache, docs, 6
    /// more". Nil without any.
    static func alsoLine(_ names: [String]) -> String? {
        let shown = names.prefix(rowNames)
        return shown.isEmpty ? nil : Strings.peerAlso(Array(shown), names.count - shown.count)
    }

    private static func isManual(_ entry: PeerNameEntry) -> Bool {
        entry.name != entry.peer
    }

    /// Whether `entry` names the peer that `place` is.
    private static func isAt(_ entry: PeerNameEntry, _ place: DeviceAddress) -> Bool {
        entry.hub == place.hub && entry.peer == place.peer.name
    }

    private func fullName(_ entry: PeerNameEntry) -> String {
        entry.short
            ? "\(entry.name).\(list.zone)" : "\(entry.name).\(entry.hubName).\(list.zone)"
    }

    /// The form of `entry` that works, the shortest one.
    private func shown(_ entry: PeerNameEntry) -> String {
        entry.short && list.support == .short ? entry.name : fullName(entry)
    }

    /// The device's names that answer: its own on the first address's hub, its own on the others,
    /// then those set by hand in the list's order. A form shows once.
    private func entries(_ device: Device) -> [PeerNameEntry] {
        let active = list.entries.filter(\.active)
        let own = device.addresses.flatMap { place in
            active.filter { !Self.isManual($0) && Self.isAt($0, place) }
        }
        let byHand = active.filter { entry in
            Self.isManual(entry) && device.addresses.contains { Self.isAt(entry, $0) }
        }
        var known = Set<String>()
        return (own + byHand).filter { known.insert(shown($0)).inserted }
    }

    /// The names a row adds to the device's own: those set by hand. While searching, the ones that
    /// match come first, also a name of its own on another hub.
    func also(_ device: Device, _ query: String) -> [String] {
        func isMatch(_ name: String) -> Bool {
            name.range(of: query, options: .caseInsensitive) != nil
        }
        var known: Set = [device.name]
        let names = entries(device)
            .filter { Self.isManual($0) || isMatch($0.name) }
            .map(\.name)
            .filter { known.insert($0).inserted }
        return names.filter(isMatch) + names.filter { !isMatch($0) }
    }

    /// Whether a name set by hand holds `query`; its own are on its addresses.
    func matches(_ device: Device, _ query: String) -> Bool {
        entries(device).contains { $0.name.range(of: query, options: .caseInsensitive) != nil }
    }

    /// The name the menu copies for the device: the first one.
    func first(_ device: Device) -> String? {
        entries(device).first.map(shown)
    }

    /// The name this device has at `address` on the hub `hub`.
    func own(hub: String, address: String) -> String? {
        list.entries
            .first {
                $0.active && !Self.isManual($0) && $0.hub == hub && $0.address == address
            }
            .map(shown)
    }

    /// Nil when no name leads to the device now.
    func page(_ device: Device) -> PeerNamesPart? {
        let entries = entries(device)
        guard !entries.isEmpty else { return nil }
        let hasOneName = device.addresses.allSatisfy { $0.peer.name == device.name }
        let first = device.addresses.first?.peer.host.address
        let leadsToFirst = device.addresses.count > 1 && entries.allSatisfy(\.short)
        let short = list.support == .short ? entries.first(where: \.short) : nil
        return PeerNamesPart(
            intro: first.flatMap { leadsToFirst ? Strings.peerNamesLeadTo($0) : nil }
                ?? Strings.peerNamesUse,
            rows: entries.map { entry in
                PeerNameRow(
                    name: shown(entry), fullName: fullName(entry), note: note(entry, hasOneName)
                )
            },
            clash: short.map { Strings.peerNamesClash($0.name) }
        )
    }

    private func note(_ entry: PeerNameEntry, _ hasOneName: Bool) -> String {
        if !entry.short, let other = list.entries.first(where: { $0.short && $0.name == entry.name })
        {
            return Self.isManual(other)
                ? Strings.peerNameShortAnother(other.hubName)
                : Strings.peerNameShortElsewhere(other.peer, other.hubName)
        }
        if Self.isManual(entry) {
            return Strings.peerNameByHand
        }
        return hasOneName ? Strings.peerNameOwn : Strings.peerNameOn(entry.hubName)
    }
}
