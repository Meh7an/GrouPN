import Foundation
import MobileCore

/// The version of the messages between the app and the extension. It goes up when a message changes
/// its meaning; new optional fields and new calls leave it. After an update an old extension can
/// still run for a moment beside the new app.
let messageContract = 1

/// Everything the app asks of the extension, which is the only one that opens the core.
public enum Call: Codable, Equatable, Sendable {
    /// Changes nothing; every answer has the state with it.
    case state

    case previewHub(bundle: Data)
    case importHub(bundle: Data, selection: Selection, name: String?)
    case selectHub(id: String)
    case renameHub(id: String, name: String)
    case removeHub(id: String)

    /// Turns the selected hub on. While the VPN is off it is noted, and comes on with the start.
    case connect(selection: Selection?)
    case disconnect
    case connectHub(id: String)
    case disconnectHub(id: String)
    case select(Selection)

    case rules
    case addRule(list: RuleList, value: String, subdomains: Bool, hub: String?)
    case updateRule(RuleRecord, list: RuleList, value: String, subdomains: Bool, hub: String?)
    case removeRule(RuleRecord)
    case importRules(file: String)
    case rulesFile

    case devices
    case peerNames
    case services
    case setServiceLevel(peer: String, protocol: ServiceProtocol, port: UInt16, level: Level?, hub: String?)
    case localServices
    case setLocalServices([LocalServiceRecord])
    case freeAddresses
    case requestAddress(host: UInt32)
    case setLanDirect(Bool)
    case diagnostics(client: String)

    case setNetworkChoice(NetworkChoice)
    case setAlerts(Bool)
    /// The app is about to stop the VPN, so that the stop isn't taken for one in iOS's Settings.
    case stopping
    /// Puts a state that can't be opened aside and begins anew. Only on the user's word.
    case startOver

    /// Whether a hub answers it, which can take seconds and must not hold up the rest.
    var asksHub: Bool {
        switch self {
        case .devices, .services, .freeAddresses: true
        default: false
        }
    }

    /// Whether it may change the state.
    var isChange: Bool {
        switch self {
        case .state, .previewHub, .rules, .rulesFile, .peerNames, .localServices, .diagnostics: false
        default: !asksHub
        }
    }

    /// How long the app waits for the answer.
    var patience: Duration {
        switch self {
        case .requestAddress, .setLocalServices, .connect, .connectHub, .select: .seconds(30)
        default: asksHub ? .seconds(30) : .seconds(10)
        }
    }
}

public enum Reply: Codable, Equatable, Sendable {
    case done
    case hubPreview(HubPreview)
    case hubImport(HubImport)
    case text(String)
    case rules([RuleRecord])
    case rulesImport(RulesImport)
    case devices(DeviceListRecord)
    case peerNames(PeerNameList)
    case services(ServiceList)
    case localServices([LocalServiceRecord])
    case addresses([UInt32])
    case diagnostics(DiagnosticsReport)
}

/// How everything stands, sent with every answer.
public struct Snapshot: Codable, Equatable, Sendable {
    public var status: Status
    /// Which hubs the user left on, whether or not they run now.
    public var leftOn: HubsLeftOn
    /// Whether the VPN runs, so that the core is awake.
    public var runs: Bool
    /// The hubs are off by themselves on a network that isn't chosen.
    public var paused: Bool
    public var choice: NetworkChoice
    public var alerts: Bool
    public var seen: [SeenNetwork]
    public var lastStop: StopCause?
    /// When iOS ended the extension within the last day, in Unix seconds.
    public var endedByIOS: [Int64]
    /// The extension's memory at the time of the answer.
    public var memory: Memory?

    /// Whether anything needs iOS's VPN: a hub left on, an *always* rule, or a service kept while
    /// off.
    public var needsVPN: Bool {
        leftOn.selected || leftOn.others || status.alwaysRules > 0 || status.servicesKept > 0
    }
}

public enum Failure: Error, Codable, Equatable, Sendable {
    case core(CoreError)
    /// The state is there and can't be opened: no key, another key, or damaged. Nothing was
    /// changed; only [`Call.startOver`] goes on.
    case unopenable(String)
    /// The iPhone wasn't unlocked since it started.
    case locked
    /// Another process has the state open.
    case busy
    /// The extension speaks another version.
    case contract(Int)
    /// The extension doesn't know the call.
    case unknownCall
    /// No answer came, so nobody knows whether a change was made: ask for the state.
    case noAnswer
    case failed(String)
}

struct Question: Codable, Sendable {
    var contract = messageContract
    var id = UUID()
    var call: Call
}

struct Answer: Codable, Sendable {
    var contract = messageContract
    var id: UUID?
    var reply: Reply?
    var failure: Failure?
    var snapshot: Snapshot?

    /// What an extension reads first: any version's question has these.
    struct Envelope: Codable {
        var contract: Int
        var id: UUID
    }

    /// The question in `data`, or the answer to send back instead.
    static func read(_ data: Data) -> Result<Question, Refusal> {
        let decoder = JSONDecoder()
        guard let envelope = try? decoder.decode(Envelope.self, from: data) else {
            return .failure(Refusal(answer: Answer(failure: .unknownCall)))
        }
        guard envelope.contract == messageContract else {
            return .failure(Refusal(answer: Answer(id: envelope.id, failure: .contract(messageContract))))
        }
        guard let question = try? decoder.decode(Question.self, from: data) else {
            return .failure(Refusal(answer: Answer(id: envelope.id, failure: .unknownCall)))
        }
        return .success(question)
    }

    struct Refusal: Error {
        var answer: Answer
    }

    func encoded() -> Data { (try? JSONEncoder().encode(self)) ?? Data() }
}
