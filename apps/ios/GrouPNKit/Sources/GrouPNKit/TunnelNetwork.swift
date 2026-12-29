import Darwin
import MobileCore
import NetworkExtension
import os

extension NEPacketTunnelNetworkSettings {
    /// iOS wants a server's address here and does nothing with it; this one is for documentation.
    private static let nowhere = "192.0.2.1"

    /// What the core asks for, in iOS's terms.
    convenience init(_ request: TunRequest) {
        self.init(tunnelRemoteAddress: Self.nowhere)
        let addresses = request.addresses.compactMap(Prefix.init)
        let routes = request.routes.compactMap(Prefix.init)
        let excluded = request.excludedRoutes.compactMap(Prefix.init)

        let ipv4 = NEIPv4Settings(
            addresses: addresses.filter(\.isIPv4).map(\.address), subnetMasks: addresses.filter(\.isIPv4).map(\.mask))
        ipv4.includedRoutes = routes.filter(\.isIPv4).map(\.ipv4Route)
        ipv4.excludedRoutes = excluded.filter(\.isIPv4).map(\.ipv4Route)
        ipv4Settings = ipv4

        let ipv6Addresses = addresses.filter { !$0.isIPv4 }
        if !ipv6Addresses.isEmpty {
            let ipv6 = NEIPv6Settings(
                addresses: ipv6Addresses.map(\.address),
                networkPrefixLengths: ipv6Addresses.map { NSNumber(value: $0.length) })
            ipv6.includedRoutes = routes.filter { !$0.isIPv4 }.map(\.ipv6Route)
            ipv6.excludedRoutes = excluded.filter { !$0.isIPv4 }.map(\.ipv6Route)
            ipv6Settings = ipv6
        }

        mtu = NSNumber(value: request.mtu)
        if !request.dnsServers.isEmpty {
            let dns = NEDNSSettings(servers: request.dnsServers)
            dns.searchDomains = request.searchDomains
            // An empty name stands for every name. iOS looks a bare name up in the domains to match,
            // not in those to search, so the peers' zone comes first.
            let others = request.matchDomains.filter { !request.searchDomains.contains($0) }
            dns.matchDomains = request.matchDomains.isEmpty ? [""] : request.searchDomains + others
            dnsSettings = dns
        }
    }

    /// A tunnel that takes no traffic, for while nothing needs one.
    static func idle() -> NEPacketTunnelNetworkSettings {
        let settings = NEPacketTunnelNetworkSettings(tunnelRemoteAddress: nowhere)
        settings.ipv4Settings = NEIPv4Settings(addresses: ["198.19.0.1"], subnetMasks: ["255.255.255.255"])
        return settings
    }
}

/// `address/length`, as the core writes addresses and routes.
struct Prefix: Equatable {
    let address: String
    let length: Int

    init?(_ text: String) {
        let parts = text.split(separator: "/")
        guard parts.count == 2, let length = Int(parts[1]) else { return nil }
        address = String(parts[0])
        self.length = length
        guard (0...(isIPv4 ? 32 : 128)).contains(length) else { return nil }
    }

    var isIPv4: Bool { !address.contains(":") }

    /// The length as an IPv4 mask.
    var mask: String {
        let bits: UInt32 = length == 0 ? 0 : ~0 << (32 - UInt32(length))
        return dotted(bits)
    }

    var ipv4Route: NEIPv4Route { NEIPv4Route(destinationAddress: address, subnetMask: mask) }

    var ipv6Route: NEIPv6Route {
        NEIPv6Route(destinationAddress: address, networkPrefixLength: NSNumber(value: length))
    }
}

func dotted(_ address: UInt32) -> String {
    [24, 16, 8, 0].map { String(address >> $0 & 255) }.joined(separator: ".")
}

/// `NEPacketTunnelFlow` as the pump needs it; a test has its own.
protocol PacketFlow: AnyObject, Sendable {
    func readPackets(completionHandler: @escaping @Sendable ([Data], [NSNumber]) -> Void)
    func writePackets(_ packets: [Data], withProtocols protocols: [NSNumber]) -> Bool
}

extension NEPacketTunnelFlow: PacketFlow {}

/// Copies packets between iOS and the core, which reads and writes a descriptor: a pair of datagram
/// sockets, one packet each. It lives as long as the tunnel; the core gets a copy of its end.
final class PacketPump: Sendable {
    private let coreEnd: Int32
    private let end: Int32
    private let flow: any PacketFlow
    private let source: any DispatchSourceRead

    private static let longest = 9000
    private static let batch = 64
    /// Without this a local datagram ends at 2,048 bytes, and the interface's are up to 4,064.
    private static let buffer: Int32 = 512 * 1024

    init?(flow: any PacketFlow) {
        var ends: [Int32] = [-1, -1]
        guard socketpair(AF_UNIX, SOCK_DGRAM, 0, &ends) == 0 else { return nil }
        for end in ends {
            var size = Self.buffer
            for option in [SO_SNDBUF, SO_RCVBUF] {
                setsockopt(end, SOL_SOCKET, option, &size, socklen_t(MemoryLayout<Int32>.size))
            }
            _ = fcntl(end, F_SETFL, fcntl(end, F_GETFL) | O_NONBLOCK)
            _ = fcntl(end, F_SETFD, FD_CLOEXEC)
        }
        (coreEnd, end) = (ends[0], ends[1])
        self.flow = flow
        source = DispatchSource.makeReadSource(fileDescriptor: ends[1], queue: DispatchQueue(label: "groupn.packets"))
        source.setEventHandler { [weak self] in self?.toSystem() }
        source.setCancelHandler { [end] in close(end) }
        source.activate()
        fromSystem()
    }

    deinit {
        source.cancel()
        close(coreEnd)
    }

    /// A descriptor of the core's own, or -1.
    func descriptor() -> Int32 { dup(coreEnd) }

    private func fromSystem() {
        flow.readPackets { [weak self] packets, _ in
            guard let self else { return }
            for packet in packets {
                // A full queue drops the packet, as a busy interface does.
                _ = packet.withUnsafeBytes { write(self.end, $0.baseAddress, $0.count) }
            }
            fromSystem()
        }
    }

    private func toSystem() {
        autoreleasepool {
            var packets: [Data] = []
            var families: [NSNumber] = []
            while packets.count < Self.batch {
                var packet = Data(count: Self.longest)
                let length = packet.withUnsafeMutableBytes { read(end, $0.baseAddress, $0.count) }
                guard length > 0 else { break }
                packet.count = length
                families.append(NSNumber(value: packet[0] >> 4 == 6 ? AF_INET6 : AF_INET))
                packets.append(packet)
            }
            if !packets.isEmpty { _ = flow.writePackets(packets, withProtocols: families) }
        }
    }
}
