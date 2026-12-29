import Darwin
import MobileCore
import Network
import NetworkExtension
import os

/// Follows the network under the VPN and tells it as the core wants it, with its kind and Wi-Fi name.
final class NetworkWatch: Sendable {
    struct Seen: Equatable, Sendable {
        var physical: PhysicalNetwork?
        var now: NetworkNow
    }

    /// How long the network waits for its Wi-Fi name before it is told without one.
    private static let nameWait: TimeInterval = 1

    private let monitor = NWPathMonitor(prohibitedInterfaceTypes: [.other, .loopback])
    private let queue = DispatchQueue(label: "groupn.network")
    private let last = OSAllocatedUnfairLock<Seen?>(initialState: nil)

    /// `told` gets the network once at first and then as it changes.
    func start(_ told: @escaping @Sendable (Seen) -> Void) {
        monitor.pathUpdateHandler = { [weak self] path in self?.follow(path, told) }
        monitor.start(queue: queue)
    }

    func stop() { monitor.cancel() }

    private func follow(_ path: NWPath, _ told: @escaping @Sendable (Seen) -> Void) {
        guard path.status == .satisfied, let interface = path.availableInterfaces.first else {
            return tell(Seen(physical: nil, now: .none), told)
        }
        let before = last.withLock { $0?.physical }
        let physical = Self.physical(interface, gateways: path.gateways, before: before)
        switch interface.type {
        case .wifi:
            let waits = OSAllocatedUnfairLock(initialState: true)
            let answer: @Sendable (String?) -> Void = { [weak self] name in
                let isFirst = waits.withLock { waits in
                    defer { waits = false }
                    return waits
                }
                if isFirst { self?.tell(Seen(physical: physical, now: .wifi(name: name)), told) }
            }
            NEHotspotNetwork.fetchCurrent { answer($0?.ssid) }
            queue.asyncAfter(deadline: .now() + Self.nameWait) { answer(nil) }
        case .cellular: tell(Seen(physical: physical, now: .mobile), told)
        default: tell(Seen(physical: physical, now: .other), told)
        }
    }

    private func tell(_ seen: Seen, _ told: (Seen) -> Void) {
        let isNew = last.withLock { last in
            defer { last = seen }
            return last != seen
        }
        if isNew { told(seen) }
    }

    /// iOS tells no DNS servers here, so the gateway stands in; only names outside the peers' zone ask
    /// it. While the VPN has the default route, iOS shows no gateway for the Wi-Fi any more, so the
    /// last one of the same interface stays.
    private static func physical(
        _ interface: NWInterface, gateways: [NWEndpoint], before: PhysicalNetwork?
    ) -> PhysicalNetwork {
        let shown = gateways.lazy.compactMap { endpoint -> String? in
            guard case let .hostPort(.ipv4(address), _) = endpoint else { return nil }
            return String("\(address)".prefix { $0 != "%" })
        }.first
        let addresses = addresses(of: interface.name)
        let isSame = before?.interface == interface.name && before?.addresses == addresses
        let gateway = shown ?? (isSame ? before?.gateway : nil)
        return PhysicalNetwork(
            interface: interface.name, index: UInt32(interface.index), resolvers: gateway.map { [$0] } ?? [],
            gateway: gateway, addresses: addresses, isLan: interface.type != .cellular)
    }

    /// The IPv4 addresses `interface` has, as `address/length`.
    static func addresses(of interface: String) -> [String] {
        var list: UnsafeMutablePointer<ifaddrs>?
        guard getifaddrs(&list) == 0 else { return [] }
        defer { freeifaddrs(list) }
        return sequence(first: list, next: { $0?.pointee.ifa_next }).compactMap { entry -> String? in
            guard let entry = entry?.pointee, String(cString: entry.ifa_name) == interface,
                let address = entry.ifa_addr, address.pointee.sa_family == UInt8(AF_INET), let mask = entry.ifa_netmask
            else { return nil }
            func value(_ pointer: UnsafeMutablePointer<sockaddr>) -> UInt32 {
                pointer.withMemoryRebound(to: sockaddr_in.self, capacity: 1) {
                    UInt32(bigEndian: $0.pointee.sin_addr.s_addr)
                }
            }
            return "\(dotted(value(address)))/\(value(mask).nonzeroBitCount)"
        }
    }
}
