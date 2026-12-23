/// An IPv4 network as the server and the agent write it: "192.168.50.0/24".
struct Ipv4Network: Sendable, Equatable {
    let address: UInt32
    let prefix: Int

    /// Reads a network address in plain form and a decimal prefix with no leading zero, with no
    /// host bits set, as the server reads it; nil when the text is not one.
    init?(_ text: String) {
        guard let slash = text.firstIndex(of: "/"),
            let address = RuleText.address(String(text[..<slash]))
        else {
            return nil
        }
        let prefixText = text[text.index(after: slash)...]
        guard (1...2).contains(prefixText.count), prefixText.allSatisfy(\.isASCIIDigit),
            prefixText.count == 1 || prefixText.first != "0",
            let prefix = Int(prefixText), prefix <= RuleText.addressBits,
            address & RuleText.mask(prefix) == address
        else {
            return nil
        }
        self.address = address
        self.prefix = prefix
    }

    /// Whether the two networks share an address.
    func overlaps(_ other: Ipv4Network) -> Bool {
        contains(other.address) || other.contains(address)
    }

    private func contains(_ address: UInt32) -> Bool {
        address & RuleText.mask(prefix) == self.address
    }
}
