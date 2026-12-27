import AgentContract
import Foundation

typealias DeviceList = Groupn_Agent_V1_DeviceList
typealias Device = Groupn_Agent_V1_Device
typealias DeviceAddress = Groupn_Agent_V1_DeviceAddress

/// Which device a row or a page is about: a hub that lists it and its name there. A hub gives a
/// name to one peer, and two hubs can give one name to two devices.
public struct DeviceKey: Sendable, Hashable {
    public var hub: String
    public var name: String

    public init(hub: String, name: String) {
        self.hub = hub
        self.name = name
    }

    init(_ place: DeviceAddress) {
        self.init(hub: place.hub, name: place.peer.name)
    }
}

/// A row's dot: filled, a dotted ring or a solid ring. The row's text says it too.
public enum PresenceKind: Sendable, Equatable {
    case online
    /// No hub that answers has the device online, and one that lists it does not answer.
    case unknown
    case offline

    init(_ presence: Presence?) {
        self =
            switch presence {
            case nil: .unknown
            case let presence?: LanText.isOnline(presence) ? .online : .offline
            }
    }
}

/// One of the addresses a row shows, with its hub's name where several hubs list peers.
public struct RowAddress: Sendable, Equatable {
    public var address: String
    public var hub: String?
}

/// One row of the peers list.
public struct PeerRow: Sendable, Equatable, Identifiable {
    public var id: DeviceKey
    public var name: String
    public var addresses: [RowAddress]
    /// "2 more", for the addresses the row leaves out.
    public var more: String?
    public var presence: PresenceKind
    /// "Node · Online · Local network · 1 subnet · 2 services", which wraps between its parts only.
    public var line: String
    /// "Also bank, files", for a device with names set by hand.
    public var also: String?
    /// The row as a screen reader says it.
    public var accessibleName: String
}

/// What the Peers view says about a hub whose peers are not listed as they are now.
public struct HubNotice: Sendable, Equatable, Identifiable {
    public var id: String
    public var title: String
    public var body: String
    /// The hub does not answer; otherwise its peers are left out on purpose.
    public var isWarning: Bool
}

/// One address on a peer's page, where several hubs list peers.
public struct AddressEntry: Sendable, Equatable, Identifiable {
    /// "On office", or "On office, as work-phone" under another name there.
    public var label: String
    public var address: String
    /// "Online · Through office", "Unknown · office can't be reached" or "Last seen 2 h ago".
    public var state: String
    /// "Copy 10.67.0.24, On office".
    public var copyName: String

    public var id: String { label + address }
}

/// The subnets a peer publishes on one hub.
public struct SubnetGroup: Sendable, Equatable, Identifiable {
    /// "Published subnet", or "Published Subnet on home" where several hubs list peers.
    public var label: String
    /// "Devices on nas-04's network, reached through nas-04".
    public var hint: String
    public var subnets: [String]

    public var id: String { label }
}

/// The peers of every connected hub (design/screens/ScreenAllPeers.dc.html), with what the rows, a
/// peer's page and the menu need around them. A list with one hub in it names no hub, so it reads
/// as it did before a device could join several.
struct Devices {
    /// How many of a device's addresses its row shows.
    private static let rowAddresses = 2

    let list: DeviceList
    /// The hubs as the last status has them.
    let hubs: [HubStatus]
    /// The selected hub's own lists, for its services; nil while its LAN can't be read.
    let snapshot: LanSnapshot?
    /// The names of every hub's peers; nil where none works, and before a read.
    let names: PeerNames?
    let text: LanText

    /// The selected hub's peers as a list of devices: what an agent that lists one hub answers,
    /// and what every agent answers while only that hub is connected.
    static func selectedOnly(_ snapshot: LanSnapshot, _ hub: HubStatus?) -> DeviceList {
        .with { list in
            if let hub {
                list.hubs = [
                    .with {
                        $0.id = hub.id
                        $0.name = hub.name
                        $0.listing = .current
                    }
                ]
            }
            list.devices = snapshot.peers.map { status in
                .with {
                    $0.name = status.peer.name
                    $0.kind = status.peer.kind
                    $0.presence = status.presence
                    $0.addresses = [
                        .with {
                            $0.hub = hub?.id ?? ""
                            $0.peer = status.peer
                            $0.presence = status.presence
                        }
                    ]
                }
            }
        }
    }

    /// The device the first of `keys` that is still listed stands for.
    func find(_ keys: [DeviceKey]) -> Device? {
        for key in keys {
            if let device = list.devices.first(where: { Self.keys($0).contains(key) }) {
                return device
            }
        }
        return nil
    }

    static func keys(_ device: Device) -> [DeviceKey] {
        device.addresses.map(DeviceKey.init)
    }

    private var selected: HubStatus? {
        hubs.first(where: \.selected)
    }

    /// The status's name for a hub, which follows a rename at once, else the list's.
    private func hubName(_ id: String) -> String? {
        hubs.first { $0.id == id }?.name ?? list.hubs.first { $0.id == id }?.name
    }

    private var listingHubs: [Groupn_Agent_V1_ListedHub] {
        list.hubs.filter { $0.listing == .current || $0.listing == .lastKnown }
    }

    /// Hub names stand beside addresses once two hubs list peers.
    private var namesHubs: Bool {
        listingHubs.count > 1
    }

    /// The hub's name for an address, where hubs are named.
    private func namedHub(_ id: String) -> String? {
        namesHubs ? hubName(id) : nil
    }

    private static func presence(_ place: DeviceAddress) -> Presence? {
        place.hasPresence ? place.presence : nil
    }

    private static func presence(_ device: Device) -> Presence? {
        device.hasPresence ? device.presence : nil
    }

    /// Whether an address that its hub has as online is reached over the local network now. The
    /// status says it as it changes, and the lists are up to `LanModel.refreshInterval` old.
    private func isLocal(_ place: DeviceAddress) -> Bool {
        PresenceKind(Self.presence(place)) == .online
            && hubs.first { $0.id == place.hub }?.lanDirect.peers.contains(place.peer.host.address)
                == true
    }

    /// "7 peers on 2 hubs · 6 online", "5 peers on home · 4 online", or "5 peers · 4 online" on a
    /// device with one hub. Empty while no hub lists its peers.
    var countLine: String {
        let count = LanText.count(list.devices.count, Strings.peersOne, Strings.peersMany)
        let listing = listingHubs
        let peers: String
        switch listing.count {
        case 0 where !list.hubs.isEmpty: return ""
        case 0: peers = count
        case 1:
            let hub = hubs.count > 1 ? hubName(listing[0].id) : nil
            peers = hub.map { Strings.onHub(count, $0) } ?? count
        default: peers = Strings.onHubs(count, listing.count)
        }
        let online = list.devices.filter { PresenceKind(Self.presence($0)) == .online }.count
        return Strings.peersCount(peers, Strings.onlineCount(online))
    }

    /// One notice per hub whose peers are not listed as they are now, in the hubs' order. A hub
    /// this device is still connecting to is about to answer and gets none.
    var notices: [HubNotice] {
        list.hubs.compactMap { hub in
            let name = hubName(hub.id) ?? hub.name
            let (title, body, isWarning): (String, String, Bool)
            switch hub.listing {
            case .lastKnown:
                (title, body, isWarning) = (
                    Strings.hubUnreachable(name), Strings.hubPeersUnknown, true
                )
            case .unanswered:
                (title, body, isWarning) = (
                    Strings.hubUnreachable(name), Strings.hubPeersLater, true
                )
            case .unused:
                (title, body, isWarning) = (
                    Strings.hubPeersUnusedTitle(name), Strings.hubPeersUnusedBody(name), false
                )
            default: return nil
            }
            return HubNotice(id: hub.id, title: title, body: body, isWarning: isWarning)
        }
    }

    // The Peers view

    func rows(_ query: String) -> [PeerRow] {
        list.devices.filter { matches($0, query) }.compactMap { row($0, query) }
    }

    /// By any name, ignoring case, by any address, and by a hub where hubs are named.
    private func matches(_ device: Device, _ query: String) -> Bool {
        let names =
            [device.name]
            + device.addresses.flatMap { [$0.peer.name, namedHub($0.hub) ?? ""] }
        return query.isEmpty
            || names.contains { $0.range(of: query, options: .caseInsensitive) != nil }
            || device.addresses.contains { $0.peer.host.address.contains(query) }
            || self.names?.matches(device, query) == true
    }

    private func row(_ device: Device, _ query: String) -> PeerRow? {
        guard let first = device.addresses.first else { return nil }
        let presence = Self.presence(device)
        var parts = [LanText.kindName(device.kind), text.presenceLine(presence)]
        if isLocal(first) {
            parts.append(Strings.peerLocal)
        }
        let subnets = Set(device.addresses.flatMap(\.peer.subnets)).count
        if subnets > 0 {
            parts.append(LanText.count(subnets, Strings.subnetsOne, Strings.subnetsMany))
        }
        let services = services(device).count
        if services > 0 {
            parts.append(LanText.count(services, Strings.servicesOne, Strings.servicesMany))
        }
        let shown = device.addresses.prefix(Self.rowAddresses).map {
            RowAddress(address: $0.peer.host.address, hub: namedHub($0.hub))
        }
        let leftOut = device.addresses.count - shown.count
        let also = names.flatMap { PeerNames.alsoLine($0.also(device, query)) }
        let spoken =
            [device.name] + (also.map { [$0] } ?? []) + parts
            + shown.map { place in place.hub.map { Strings.onHub(place.address, $0) } ?? place.address }
            + (leftOut > 0 ? [Strings.moreAddressesSpoken(leftOut)] : [])
        return PeerRow(
            id: DeviceKey(first),
            name: device.name,
            addresses: shown,
            more: leftOut > 0 ? Strings.moreAddresses(leftOut) : nil,
            presence: PresenceKind(presence),
            line: LanText.wrappingLine(parts),
            also: also,
            accessibleName: spoken.joined(separator: Strings.nameSeparator)
        )
    }

    /// The device's place on the selected hub. A list from an agent that names no hub is that
    /// hub's.
    private func selectedPlace(_ device: Device) -> DeviceAddress? {
        guard let selected else { return device.addresses.first }
        return device.addresses.first { $0.hub == selected.id }
    }

    /// What the device announces on the selected hub, by its name there.
    private func services(_ device: Device) -> [ServiceEntry] {
        guard let snapshot, let place = selectedPlace(device) else { return [] }
        return snapshot.servicesOf(place.peer.name)
    }

    /// "nas-04 · Online · Local network · 10.66.0.24 on home", which copies the first address.
    func trayPeer(_ device: Device) -> TrayPeer? {
        guard let first = device.addresses.first else { return nil }
        let address = first.peer.host.address
        let parts = [
            device.name, text.presenceLine(Self.presence(device)),
            isLocal(first) ? Strings.peerLocal : "",
            namedHub(first.hub).map { Strings.onHub(address, $0) } ?? address,
        ]
        return TrayPeer(
            name: device.name,
            address: address,
            label: parts.filter { !$0.isEmpty }.joined(separator: Strings.lineSeparator)
        )
    }

    /// "nas-04 · Online", which copies the name; nil for a device without one that answers.
    func trayName(_ device: Device) -> TrayName? {
        guard let name = names?.first(device) else { return nil }
        let parts = [name, text.presenceLine(Self.presence(device))]
        return TrayName(name: name, label: parts.joined(separator: Strings.lineSeparator))
    }

    // A peer's page

    func page(_ device: Device) -> PeerPage {
        let first = device.addresses.first
        let presence = Self.presence(device)
        let isPhone = device.kind == .app
        let hasGroupnApp = device.addresses.contains(where: \.peer.groupnApp)
        let place = selectedPlace(device)
        let hub = hubs.count > 1 ? selected?.name : nil
        let services = snapshot.map { lists in
            self.services(device).map { lists.row($0, text, hub: hub) }
        }
        let isServicesVisible =
            place != nil && services != nil
            && (!isPhone || (hasGroupnApp && services?.isEmpty == false))
        let named = namesHubs ? selected?.name : nil
        return PeerPage(
            subtitle: [
                LanText.kindName(device.kind),
                namesHubs ? text.presenceLine(presence) : text.detailPresenceLine(presence),
            ].joined(separator: Strings.lineSeparator),
            address: first?.peer.host.address ?? "",
            path: first.flatMap { $0.hasPresence ? path($0) : nil },
            entries: namesHubs ? device.addresses.map { entry(device, $0) } : [],
            names: names?.page(device),
            subnets: device.addresses.filter { !$0.peer.subnets.isEmpty }.map { place in
                SubnetGroup(
                    label: Strings.publishedSubnets(place.peer.subnets.count, namedHub(place.hub)),
                    hint: Strings.subnetHint(place.peer.name),
                    subnets: place.peer.subnets
                )
            },
            servicesTitle: place == nil
                ? Strings.peerServices
                : named.map { Strings.onHub(Strings.peerServices, $0) } ?? Strings.peerServices,
            services: services ?? [],
            isServicesVisible: isServicesVisible,
            noServicesText: named.map { Strings.noServicesAnnounced(device.name, on: $0) }
                ?? Strings.noServicesAnnounced(device.name),
            servicesNote: place == nil && !isPhone
                ? selected.map { Strings.servicesOfSelected($0.name) } : nil,
            isPhoneNoteVisible: isPhone && !hasGroupnApp
        )
    }

    /// "Local network, encrypted" or "Through home"; nil from an agent that names no hub.
    private func path(_ place: DeviceAddress) -> String? {
        isLocal(place) ? Strings.peerPathLocal : hubName(place.hub).map(Strings.peerPathHub)
    }

    private func entry(_ device: Device, _ place: DeviceAddress) -> AddressEntry {
        let hub = hubName(place.hub) ?? ""
        let label =
            place.peer.name == device.name
            ? Strings.addressOn(hub) : Strings.addressOn(hub, as: place.peer.name)
        let presence = Self.presence(place)
        let reason: String? =
            switch PresenceKind(presence) {
            case .online: path(place)
            case .offline: nil
            case .unknown: Strings.hubUnreachable(hub)
            }
        let address = place.peer.host.address
        return AddressEntry(
            label: label,
            address: address,
            state: [text.presenceLine(presence), reason].compactMap { $0 }
                .joined(separator: Strings.lineSeparator),
            copyName: Strings.copyAddress(address, label)
        )
    }
}

/// What a peer's page shows about a device that is still listed.
struct PeerPage: Equatable {
    /// "Node · Online · seen 48 s ago"; without the time where each address has its own state.
    var subtitle = ""
    var address = ""
    var path: String?
    /// An entry per address where several hubs list peers, in place of `address` and `path`.
    var entries: [AddressEntry] = []
    var names: PeerNamesPart?
    var subnets: [SubnetGroup] = []
    var servicesTitle = ""
    var services: [ServiceRow] = []
    var isServicesVisible = false
    var noServicesText = ""
    var servicesNote: String?
    var isPhoneNoteVisible = false
}
