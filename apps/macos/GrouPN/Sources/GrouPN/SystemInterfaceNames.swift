import SystemConfiguration

/// The names System Settings gives the network interfaces, read from SystemConfiguration as
/// this user: "en0" is "Wi-Fi", "en11" "USB 10/100/1000 LAN". Tunnels and most virtual
/// interfaces have none, and keep the agent's name.
enum SystemInterfaceNames {
    @MainActor
    static func load() -> [String: String] {
        guard let interfaces = SCNetworkInterfaceCopyAll() as? [SCNetworkInterface] else {
            return [:]
        }
        var names: [String: String] = [:]
        for interface in interfaces {
            guard
                let bsd = SCNetworkInterfaceGetBSDName(interface) as String?,
                let name = SCNetworkInterfaceGetLocalizedDisplayName(interface) as String?,
                !name.isEmpty
            else { continue }
            names[bsd] = name
        }
        return names
    }
}
