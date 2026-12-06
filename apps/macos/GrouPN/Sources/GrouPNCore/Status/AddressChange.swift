import AgentContract
import Foundation
import Observation

/// The Change My Address sheet (design/screens/ScreenRouting.dc.html): the overlay's prefix, a
/// host number typed or picked from the server's free ones, and the agent's answer. A number
/// another peer holds is sent anyway, so the server names that peer; it refuses before anything
/// on this device changes.
@MainActor
@Observable
public final class AddressChange {
    @ObservationIgnored private let gateway: any AgentGateway
    @ObservationIgnored private let currentHost: UInt32?
    @ObservationIgnored private var free: [UInt32] = []

    /// The address this device has now.
    public let current: String
    /// "10.66.0.", shown before the field.
    public let prefix: String

    public var input = "" {
        didSet {
            validate()
            suggestions = HostNumbers.suggest(free, input)
        }
    }

    /// Why the number cannot be used; nil while it can or the field is empty.
    public private(set) var fieldError: String?
    /// A refusal not about the number, or a failed read of the free ones.
    public private(set) var error: String?
    public private(set) var isChanging = false
    /// Free host numbers that start with what is typed, lowest first.
    public private(set) var suggestions: [String] = []
    /// The number to move to; nil while the field is empty or not valid.
    public private(set) var host: UInt32?
    /// The address the agent moved this device to; nil until it did.
    public private(set) var moved: String?

    public init(gateway: any AgentGateway, current: String) {
        self.gateway = gateway
        self.current = current
        let dot = current.lastIndex(of: ".")
        prefix = dot.map { String(current[...$0]) } ?? ""
        currentHost = dot.flatMap { UInt32(current[current.index(after: $0)...]) }
    }

    public var intro: String {
        Strings.addressChangeNow(current)
    }

    public var canEdit: Bool {
        !isChanging
    }

    public var canChange: Bool {
        !isChanging && host != nil && fieldError == nil
    }

    /// Reads the free host numbers for the suggestions.
    public func load() async {
        do {
            switch try await gateway.listFreeAddresses().result {
            case .free(let list):
                free = list.hosts.map(\.number)
                error = free.isEmpty ? Strings.errorPoolFull : nil
                suggestions = HostNumbers.suggest(free, input)
            case .error(let refusal):
                error = Names.describe(refusal)
            case nil:
                error = Strings.errorRefused
            }
        } catch {
            self.error = Strings.errorUnavailable
        }
    }

    /// Asks the agent to move this device. Returns true once it moved; otherwise the reason
    /// shows on the field or above it.
    public func change() async -> Bool {
        guard canChange, let host else { return false }
        isChanging = true
        error = nil
        defer { isChanging = false }
        do {
            switch try await gateway.requestAddress(host).result {
            case .lease(let lease):
                let leased = lease.host.address
                moved = leased.isEmpty ? prefix + String(host) : leased
                return true
            case .error(let refusal):
                showRefusal(refusal)
            case nil:
                error = Strings.errorRefused
            }
        } catch AgentCallError.unavailable {
            // The deadline or a lost agent can come after the server moved this device.
            error = Strings.addressChangeUnknown
        } catch {
            self.error = Strings.errorRefused
        }
        return false
    }

    private func showRefusal(_ refusal: ResponseError) {
        let text = Names.describe(refusal)
        if case .server(let server)? = refusal.kind, case .addressTaken? = server.code {
            fieldError = text
        } else {
            error = text
        }
    }

    private func validate() {
        if input.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            host = nil
            fieldError = nil
            return
        }
        guard let parsed = HostNumbers.parse(input) else {
            host = nil
            fieldError = Strings.addressNotANumber
            return
        }
        host = parsed
        fieldError = parsed == currentHost ? Strings.addressIsCurrent(current) : nil
    }
}
