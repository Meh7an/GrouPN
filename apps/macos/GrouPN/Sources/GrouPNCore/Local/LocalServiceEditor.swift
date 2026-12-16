import AgentContract
import Foundation
import Observation

/// One service on this device's services page.
public struct LocalServiceRow: Sendable, Equatable, Identifiable {
    /// Its place in the saved list, which every change sends whole.
    public var index: Int
    public var name: String
    public var announced: Bool
    /// "UDP 27015 · Announced to peers".
    public var detail: String
    /// The row as a screen reader says it.
    public var accessibleName: String
    /// The announce switch's name: "Announce Game server to peers".
    public var switchName: String
    /// The row's menu button: "More options for Game server".
    public var optionsName: String

    public var id: Int { index }

    init(_ local: LocalService, index: Int) {
        let service = local.service
        let endpoint = LanText.port(service.transport, service.port)
        let state = local.announced ? Strings.announcedToPeers : Strings.notAnnounced
        self.index = index
        name = service.name
        announced = local.announced
        detail = [endpoint, state].joined(separator: Strings.lineSeparator)
        accessibleName = [service.name, endpoint, state].joined(separator: Strings.nameSeparator)
        switchName = Strings.announceSwitchName(service.name)
        optionsName = Strings.serviceOptions(service.name)
    }
}

/// The Add a Service and Edit sheets: a name, TCP or UDP, and a port, checked as the agent
/// checks them, plus one protocol and port per device. A field says what is wrong only once it
/// was typed in.
@MainActor
@Observable
public final class LocalServiceEditor {
    /// The longest name the agent takes, in characters.
    public static let maxNameLength = 64
    /// The protocol picker's choices, in order.
    public static let transports: [Transport] = [.tcp, .udp]

    @ObservationIgnored private let editing: ServiceSpec?
    @ObservationIgnored private let announced: Bool
    @ObservationIgnored private let others: [ServiceSpec]
    @ObservationIgnored private var nameTyped = false
    @ObservationIgnored private var portTyped = false

    /// A text field writes its text back as it takes focus; only a change counts as typing.
    public var name = "" {
        didSet {
            guard name != oldValue else { return }
            nameTyped = true
            check()
        }
    }

    public var transport = Transport.tcp {
        didSet { check() }
    }

    public var port = "" {
        didSet {
            guard port != oldValue else { return }
            portTyped = true
            check()
        }
    }

    /// The level peers get by default; an edit keeps the service's own.
    public var level = AccessLevel.lan

    public private(set) var nameError: String?
    public private(set) var portError: String?
    /// Why the agent refused the last save; nil before one.
    public internal(set) var saveError: String?
    public internal(set) var isSaving = false
    public private(set) var isValid = false

    convenience init(editing: LocalService?, others: [LocalService]) {
        self.init(
            spec: editing.map(\.service),
            announced: editing?.announced ?? true,
            others: others.map(\.service)
        )
    }

    /// The sheet for another peer's service, which admin edits as its bare spec.
    convenience init(spec: ServiceSpec?, others: [ServiceSpec]) {
        self.init(spec: spec, announced: true, others: others)
    }

    private init(spec: ServiceSpec?, announced: Bool, others: [ServiceSpec]) {
        editing = spec
        self.announced = announced
        self.others = others
        if let service = spec {
            name = service.name
            transport = service.transport == .udp ? .udp : .tcp
            port = String(service.port)
            level = LevelText.known(service.level)
            nameTyped = true
            portTyped = true
        }
        check()
    }

    public var isNew: Bool {
        editing == nil
    }

    public var title: String {
        editing.map { Strings.editServiceTitle($0.name) } ?? Strings.addServiceTitle
    }

    public var saveLabel: String {
        isNew ? Strings.add : Strings.save
    }

    public var canSave: Bool {
        isValid && !isSaving
    }

    /// The service as it would be saved; nil while a field is not valid.
    func build() -> LocalService? {
        guard let spec = buildSpec() else { return nil }
        return .with {
            $0.service = spec
            $0.announced = announced
        }
    }

    /// The service's name, protocol and port; nil while a field is not valid.
    func buildSpec() -> ServiceSpec? {
        guard isValid, let number = portNumber else { return nil }
        return .with {
            $0.name = trimmedName
            $0.transport = transport
            $0.port = number
            // Unspecified reads as LAN, so LAN is left unset as before levels.
            if LevelText.known(level) != .lan {
                $0.level = level
            }
        }
    }

    /// The sheet's level choices: "Follows their profile" and on.
    public static let levels = LevelText.levels

    public static func levelName(_ level: AccessLevel) -> String {
        LevelText.peerChoice(level)
    }

    private var trimmedName: String {
        name.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    private var portNumber: UInt32? {
        let text = port.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty, text.allSatisfy(\.isASCIIDigit), let number = UInt32(text),
            (1...UInt32(UInt16.max)).contains(number)
        else {
            return nil
        }
        return number
    }

    private func check() {
        let nameProblem = Self.nameProblem(trimmedName)
        let number = portNumber
        let portProblem: String? =
            if let number {
                taken(number)
                    ? Strings.serviceDuplicate(LanText.port(transport, number)) : nil
            } else {
                Strings.servicePortInvalid
            }
        nameError = nameTyped ? nameProblem : nil
        portError = portTyped || number != nil ? portProblem : nil
        isValid = nameProblem == nil && portProblem == nil
    }

    /// The agent's rules for a service name, after the edges are trimmed.
    private static func nameProblem(_ name: String) -> String? {
        if name.isEmpty {
            return Strings.serviceNameEmpty
        }
        if name.unicodeScalars.count > maxNameLength {
            return Strings.serviceNameTooLong(maxNameLength)
        }
        let control = name.unicodeScalars.contains { $0.properties.generalCategory == .control }
        return control ? Strings.serviceNameControl : nil
    }

    private func taken(_ port: UInt32) -> Bool {
        others.contains { $0.transport == transport && $0.port == port }
    }
}
