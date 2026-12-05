import AgentContract

public typealias AgentStatus = Groupn_Agent_V1_AgentStatus
public typealias Profile = Groupn_Agent_V1_Profile
public typealias Exit = Groupn_Agent_V1_Exit
/// The typed error a unary response carries instead of its result.
public typealias ResponseError = Groupn_Agent_V1_Error

/// The calls the app makes to the local agent. Each returns the contract's response as it is;
/// a fault below the contract throws an `AgentCallError`.
public protocol AgentGateway: Sendable {
    /// Streams the status into `onStatus`: the current one first, then every change. It returns
    /// when the agent ends the stream, and throws when the stream fails or the task is cancelled.
    func watchStatus(_ onStatus: @escaping @Sendable (AgentStatus) async -> Void) async throws

    /// Starts connecting with the saved selection.
    func connect() async throws(AgentCallError) -> Groupn_Agent_V1_ConnectResponse

    /// Disconnects, or cancels a connect in progress.
    func disconnect() async throws(AgentCallError) -> Groupn_Agent_V1_DisconnectResponse

    /// Describes a bundle file without importing it.
    func previewBundle(_ bundle: [UInt8]) async throws(AgentCallError)
        -> Groupn_Agent_V1_PreviewBundleResponse

    /// Imports a bundle file as this device's profile.
    func importBundle(_ bundle: [UInt8], startProfile: Profile, connect: Bool)
        async throws(AgentCallError) -> Groupn_Agent_V1_ImportBundleResponse
}

/// A call that failed below the contract.
public enum AgentCallError: Error, Equatable {
    /// The agent does not answer: it is stopped, still starting, or went away.
    case unavailable(String)
    /// The agent answered with a fault, such as a call it does not have.
    case fault(String)
}
