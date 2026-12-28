import Darwin
import NetworkExtension
import os

/// The core's `Host` on iOS: one tunnel for the life of the extension, whose settings change, and
/// a descriptor of its own for each `openTun`, which the core closes.
final class Bridge: Host, @unchecked Sendable {
    private unowned let provider: NEPacketTunnelProvider
    private let packets: Setup.Packets
    private let pump = OSAllocatedUnfairLock<Pump?>(uncheckedState: nil)
    private let stopping = OSAllocatedUnfairLock(initialState: false)

    init(provider: NEPacketTunnelProvider, packets: Setup.Packets) {
        self.provider = provider
        self.packets = packets
    }

    var counters: String { pump.withLock { $0?.counters ?? "descriptor" } }

    func protect(fd: Int32) -> Bool { true }

    func tunnelIndex() -> UInt32 { UInt32(provider.virtualInterface?.index ?? 0) }

    func log(level: LogLevel, target: String, message: String) {
        TrialLog.add("core \(level)", "\(target): \(message)")
    }

    /// Once iOS stops the tunnel it never answers a change of its settings, which cost 10 s at each
    /// stop. The core then gets its descriptor without one.
    func stop() { stopping.withLock { $0 = true } }

    /// Whether the core was opened by a message while the VPN is off, so that no tunnel is to be had.
    var isOff = false

    func openTun(request: TunRequest) -> Int32 {
        if isOff {
            TrialLog.add("tunnel", "the core asked for a tunnel while the VPN is off")
            return -1
        }
        if stopping.withLock({ $0 }) { return packets == .descriptor ? descriptor() : flow() }
        TrialLog.add(
            "tunnel",
            "settings: \(request.addresses.count) addresses, routes \(request.routes), out \(request.excludedRoutes.count), "
                + "dns \(request.dnsServers), search \(request.searchDomains), mtu \(request.mtu)")
        let started = ContinuousClock.now
        let done = DispatchSemaphore(value: 0)
        let refused = OSAllocatedUnfairLock<String?>(initialState: nil)
        provider.setTunnelNetworkSettings(settings(request)) { error in
            refused.withLock { $0 = error.map { "\($0)" } }
            done.signal()
        }
        guard done.wait(timeout: .now() + 10) == .success else {
            TrialLog.add("tunnel", "settings took more than 10 s")
            return -1
        }
        if let refused = refused.withLock({ $0 }) {
            TrialLog.add("tunnel", "settings refused: \(refused)")
            return -1
        }
        TrialLog.add(
            "tunnel", "settings in \(ContinuousClock.now - started), interface \(provider.virtualInterface?.name ?? "none")")
        switch packets {
        case .descriptor: return descriptor()
        case .flow: return flow()
        }
    }

    private func settings(_ request: TunRequest) -> NEPacketTunnelNetworkSettings {
        let settings = NEPacketTunnelNetworkSettings(tunnelRemoteAddress: "192.0.2.1")
        let addresses = request.addresses.compactMap(Addresses.split)
        let ipv4 = NEIPv4Settings(addresses: addresses.map(\.address), subnetMasks: addresses.map(\.mask))
        // iOS routes only what it is told, not the networks of the interface's own addresses as Android
        // does, so without this the questions to the VPN's resolver leave over Wi-Fi.
        ipv4.includedRoutes = routes(request.routes) + routes(request.dnsServers.map { "\($0)/32" })
        ipv4.excludedRoutes = routes(request.excludedRoutes)
        settings.ipv4Settings = ipv4
        settings.mtu = NSNumber(value: request.mtu)
        if !request.dnsServers.isEmpty {
            let dns = NEDNSSettings(servers: request.dnsServers)
            dns.searchDomains = request.searchDomains
            // Unlike Android, iOS can ask the VPN for some names only: the peers' zone while the
            // internet stays outside, every name otherwise.
            let takesAll = request.routes.contains { $0.hasSuffix("/0") || $0.hasSuffix("/1") }
            dns.matchDomains = takesAll || request.searchDomains.isEmpty ? [""] : request.searchDomains
            settings.dnsSettings = dns
        }
        return settings
    }

    private func routes(_ texts: [String]) -> [NEIPv4Route] {
        texts.compactMap(Addresses.split).map {
            NEIPv4Route(destinationAddress: $0.address, subnetMask: $0.mask)
        }
    }

    /// The tunnel's own descriptor, which iOS does not document: the one utun socket with the name
    /// of `virtualInterface`.
    private func descriptor() -> Int32 {
        guard let name = provider.virtualInterface?.name else { return -1 }
        for candidate in Int32(0)..<1024 where utunName(candidate) == name {
            TrialLog.add("tunnel", "descriptor \(candidate) is \(name)")
            return dup(candidate)
        }
        TrialLog.add("tunnel", "NO DESCRIPTOR for \(name)")
        return -1
    }

    private func utunName(_ descriptor: Int32) -> String? {
        // SYSPROTO_CONTROL and UTUN_OPT_IFNAME, whose headers the iOS SDK leaves out.
        var name = [CChar](repeating: 0, count: Int(IFNAMSIZ))
        var length = socklen_t(name.count)
        guard getsockopt(descriptor, 2, 2, &name, &length) == 0 else { return nil }
        return String(cString: name)
    }

    /// One end of the pair that stands in for `packetFlow`; the pump holds the other.
    private func flow() -> Int32 {
        pump.withLock { held in
            if held == nil { held = Pump(flow: provider.packetFlow) }
            return held.map { dup($0.coreEnd) } ?? -1
        }
    }
}

/// Copies packets between `packetFlow` and a pair of datagram sockets, one packet each.
final class Pump: @unchecked Sendable {
    let coreEnd: Int32
    private let end: Int32
    private let flow: NEPacketTunnelFlow
    private let source: DispatchSourceRead
    private let counts = OSAllocatedUnfairLock(initialState: (fromSystem: 0, toSystem: 0, dropped: 0))
    private static let longest = 9000
    private static let batch = 64

    init?(flow: NEPacketTunnelFlow) {
        var ends: [Int32] = [-1, -1]
        guard socketpair(AF_UNIX, SOCK_DGRAM, 0, &ends) == 0 else { return nil }
        // Apple's local datagrams are 2,048 bytes at most until the buffers say otherwise.
        var size: Int32 = 512 * 1024
        for end in ends {
            setsockopt(end, SOL_SOCKET, SO_SNDBUF, &size, socklen_t(MemoryLayout<Int32>.size))
            setsockopt(end, SOL_SOCKET, SO_RCVBUF, &size, socklen_t(MemoryLayout<Int32>.size))
            _ = fcntl(end, F_SETFL, fcntl(end, F_GETFL) | O_NONBLOCK)
        }
        (coreEnd, end) = (ends[0], ends[1])
        self.flow = flow
        source = DispatchSource.makeReadSource(fileDescriptor: ends[1], queue: DispatchQueue(label: "trial.pump"))
        source.setEventHandler { [weak self] in self?.toSystem() }
        source.resume()
        fromSystem()
    }

    var counters: String {
        counts.withLock { "in \($0.fromSystem) out \($0.toSystem) dropped \($0.dropped)" }
    }

    private func fromSystem() {
        flow.readPackets { [weak self] packets, _ in
            guard let self else { return }
            var dropped = 0
            for packet in packets {
                let sent = packet.withUnsafeBytes { write(self.end, $0.baseAddress, $0.count) }
                if sent < 0 { dropped += 1 }
            }
            counts.withLock {
                $0.fromSystem += packets.count
                $0.dropped += dropped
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
            guard !packets.isEmpty else { return }
            flow.writePackets(packets, withProtocols: families)
            counts.withLock { $0.toSystem += packets.count }
        }
    }
}

enum Addresses {
    /// `address/prefix` as iOS wants it, with a mask.
    static func split(_ text: String) -> (address: String, mask: String)? {
        let parts = text.split(separator: "/")
        guard parts.count == 2, let prefix = UInt32(parts[1]), prefix <= 32, !parts[0].contains(":") else { return nil }
        let mask: UInt32 = prefix == 0 ? 0 : ~0 << (32 - prefix)
        return (String(parts[0]), [24, 16, 8, 0].map { String(mask >> $0 & 255) }.joined(separator: "."))
    }

    /// The first address of `network`, which is the hub's.
    static func first(in network: String) -> String {
        let bytes = network.prefix { $0 != "/" }.split(separator: ".")
        return bytes.dropLast().joined(separator: ".") + ".1"
    }

    /// The IPv4 addresses `interface` has, as `address/prefix`.
    static func ipv4(of interface: String) -> [String] {
        var list: UnsafeMutablePointer<ifaddrs>?
        guard getifaddrs(&list) == 0 else { return [] }
        defer { freeifaddrs(list) }
        return sequence(first: list, next: { $0?.pointee.ifa_next }).compactMap { entry -> String? in
            guard let entry = entry?.pointee, String(cString: entry.ifa_name) == interface,
                let address = entry.ifa_addr, address.pointee.sa_family == UInt8(AF_INET),
                let mask = entry.ifa_netmask
            else { return nil }
            func value(_ pointer: UnsafeMutablePointer<sockaddr>) -> UInt32 {
                pointer.withMemoryRebound(to: sockaddr_in.self, capacity: 1) {
                    UInt32(bigEndian: $0.pointee.sin_addr.s_addr)
                }
            }
            let host = value(address)
            let text = [24, 16, 8, 0].map { String(host >> $0 & 255) }.joined(separator: ".")
            return "\(text)/\(value(mask).nonzeroBitCount)"
        }
    }
}
