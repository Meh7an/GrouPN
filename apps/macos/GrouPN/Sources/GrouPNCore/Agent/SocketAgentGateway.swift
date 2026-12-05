import AgentContract
import Foundation
import GRPCCore
import GRPCNIOTransportHTTP2Posix

/// The agent over its Unix socket, as M0.4 proved it: every call opens its own client, so a
/// restarted agent is found again with no connection backoff in the way.
public struct SocketAgentGateway: AgentGateway {
    /// How long a unary call may take before it counts as the agent not answering.
    static let callTimeout = Duration.seconds(30)

    public let socketPath: String

    public init(socketPath: String) {
        self.socketPath = socketPath
    }

    public func watchStatus(
        _ onStatus: @escaping @Sendable (AgentStatus) async -> Void
    ) async throws {
        do {
            try await withAgent { agent in
                try await agent.watchStatus(Groupn_Agent_V1_WatchStatusRequest()) { response in
                    for try await message in response.messages {
                        await onStatus(message.status)
                    }
                }
            }
        } catch let error as RPCError {
            throw Self.translate(error)
        }
    }

    public func connect() async throws(AgentCallError) -> Groupn_Agent_V1_ConnectResponse {
        try await unary { agent, options in
            try await agent.connect(Groupn_Agent_V1_ConnectRequest(), options: options)
        }
    }

    public func disconnect() async throws(AgentCallError) -> Groupn_Agent_V1_DisconnectResponse {
        try await unary { agent, options in
            try await agent.disconnect(Groupn_Agent_V1_DisconnectRequest(), options: options)
        }
    }

    public func previewBundle(_ bundle: [UInt8]) async throws(AgentCallError)
        -> Groupn_Agent_V1_PreviewBundleResponse
    {
        var request = Groupn_Agent_V1_PreviewBundleRequest()
        request.bundle = Data(bundle)
        return try await unary { [request] agent, options in
            try await agent.previewBundle(request, options: options)
        }
    }

    public func importBundle(_ bundle: [UInt8], startProfile: Profile, connect: Bool)
        async throws(AgentCallError) -> Groupn_Agent_V1_ImportBundleResponse
    {
        var request = Groupn_Agent_V1_ImportBundleRequest()
        request.bundle = Data(bundle)
        request.startProfile = startProfile
        request.connect = connect
        return try await unary { [request] agent, options in
            try await agent.importBundle(request, options: options)
        }
    }

    private typealias Agent = Groupn_Agent_V1_Agent.Client<HTTP2ClientTransport.Posix>

    private func unary<Response: Sendable>(
        _ call: @Sendable (Agent, CallOptions) async throws -> Response
    ) async throws(AgentCallError) -> Response {
        var options = CallOptions.defaults
        options.timeout = Self.callTimeout
        do {
            return try await withAgent { agent in try await call(agent, options) }
        } catch let error as RPCError {
            throw Self.translate(error)
        } catch {
            throw .fault(String(describing: error))
        }
    }

    private func withAgent<Result: Sendable>(
        _ body: (Agent) async throws -> Result
    ) async throws -> Result {
        try await withGRPCClient(
            transport: .http2NIOPosix(
                // Without an authority grpc-swift sends the socket path as :authority; tonic
                // accepts any, so a plain host name keeps the request ordinary.
                target: .unixDomainSocket(path: socketPath, authority: "localhost"),
                transportSecurity: .plaintext
            )
        ) { client in
            try await body(Agent(wrapping: client))
        }
    }

    /// Unavailable, a missed deadline and a cancelled call mean the agent is away; any other
    /// code is a fault.
    static func translate(_ error: RPCError) -> AgentCallError {
        switch error.code {
        case .unavailable, .deadlineExceeded, .cancelled:
            .unavailable(error.message)
        default:
            .fault(error.message)
        }
    }
}
