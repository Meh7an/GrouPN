import AgentContract
import Observation

/// The Change the REALITY SNI sheet: one domain name, other than the current one.
@MainActor
@Observable
public final class SniForm {
    @ObservationIgnored private let current: String

    public var input = "" {
        didSet { check() }
    }

    /// The name to send; nil while the field is empty or not valid.
    public private(set) var sni: String?
    public private(set) var inputError: String?
    /// The server's refusal, shown above the field.
    public internal(set) var error: String?
    public internal(set) var isBusy = false

    public init(current: String) {
        self.current = current
    }

    /// "Now www.example.com."
    public var now: String {
        Strings.adminSniNow(current)
    }

    public var canEdit: Bool {
        !isBusy
    }

    public var canSave: Bool {
        sni != nil && !isBusy
    }

    private func check() {
        let normalized = DomainNames.normalize(input)
        inputError =
            if input.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                nil
            } else if let normalized {
                normalized == current ? Strings.adminSniSame : nil
            } else {
                Strings.adminDomainInvalid
            }
        sni = inputError == nil ? normalized : nil
    }
}

/// The Turn On and Change sheets of the CDN fallback: its proxied domain, the origin port
/// Cloudflare connects to, and an optional clean address for devices to dial. A running
/// fallback keeps its port; moving it means turning it off first.
@MainActor
@Observable
public final class CdnForm {
    /// Cloudflare's HTTPS ports other than 443, which REALITY holds.
    public nonisolated static let ports: [UInt32] = [2053, 2083, 2087, 2096, 8443]

    @ObservationIgnored private let current: CdnSettings?

    public var domain = "" {
        didSet {
            let typed = !domain.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            domainError = typed && DomainNames.normalize(domain) == nil
                ? Strings.adminDomainInvalid
                : nil
        }
    }

    public private(set) var domainError: String?
    public var port = CdnForm.ports[0]

    public var edge = "" {
        didSet {
            let typed = !edge.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            edgeError = typed && DomainNames.normalizeHost(edge) == nil
                ? Strings.adminEdgeInvalid
                : nil
        }
    }

    public private(set) var edgeError: String?
    /// The server's refusal, shown above the fields.
    public internal(set) var error: String?
    public internal(set) var isBusy = false

    public init(current: CdnSettings?) {
        self.current = current
        if let current {
            domain = current.domain
            edge = current.edge
            port = Self.ports.contains(current.originPort) ? current.originPort : Self.ports[0]
        }
    }

    public var isNew: Bool {
        current == nil
    }

    public var title: String {
        isNew ? Strings.adminCdnOnTitle : Strings.adminCdnChangeTitle
    }

    public var saveLabel: String {
        isNew ? Strings.adminCdnOnButton : Strings.save
    }

    /// A running fallback keeps its port.
    public var canPickPort: Bool {
        isNew && !isBusy
    }

    public var isPortLocked: Bool {
        !isNew
    }

    public var canEdit: Bool {
        !isBusy
    }

    public var canSave: Bool {
        guard !isBusy, let settings = toSettings() else { return false }
        return settings != current
    }

    /// The settings to send; nil while a field is not valid.
    public func toSettings() -> CdnSettings? {
        guard let domain = DomainNames.normalize(domain), Self.ports.contains(port) else {
            return nil
        }
        var settings = CdnSettings()
        settings.domain = domain
        settings.originPort = port
        if !edge.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            guard let edge = DomainNames.normalizeHost(edge) else { return nil }
            settings.edge = edge
        }
        return settings
    }
}
