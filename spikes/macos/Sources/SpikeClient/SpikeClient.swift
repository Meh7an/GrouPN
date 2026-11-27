import GRPCCore
import GRPCNIOTransportHTTP2Posix

public typealias Tick = Groupn_Spike_V1_Tick
public typealias Caller = Groupn_Spike_V1_Caller

/// The spike daemon's gRPC service, reached over its Unix socket.
public struct SpikeConnection: Sendable {
    /// Where the daemon installed by GrouPNSpike.pkg listens.
    public static let daemonSocket = "/var/run/groupn-spike/ipc.sock"

    public let socketPath: String

    public init(socketPath: String = SpikeConnection.daemonSocket) {
        self.socketPath = socketPath
    }

    /// Streams a tick every `intervalMs` into `onTick` until the server ends the stream,
    /// `onTick` throws, or the calling task is cancelled.
    public func watch(
        intervalMs: UInt32,
        onTick: @escaping @Sendable (Tick) async throws -> Void
    ) async throws {
        var request = Groupn_Spike_V1_WatchRequest()
        request.intervalMs = intervalMs
        try await withSpike { spike in
            try await spike.watch(request) { response in
                for try await tick in response.messages {
                    try await onTick(tick)
                }
            }
        }
    }

    /// Returns the caller's identity as the daemon saw it when the connection was accepted.
    public func whoAmI() async throws -> Caller {
        try await withSpike { spike in
            try await spike.whoAmI(Groupn_Spike_V1_WhoAmIRequest())
        }
    }

    private func withSpike<Result: Sendable>(
        _ body: (Groupn_Spike_V1_Spike.Client<HTTP2ClientTransport.Posix>) async throws -> Result
    ) async throws -> Result {
        try await withGRPCClient(
            transport: .http2NIOPosix(
                // Without an authority grpc-swift sends the socket path as :authority; tonic
                // accepts any, so a plain host name keeps the request ordinary.
                target: .unixDomainSocket(path: socketPath, authority: "localhost"),
                transportSecurity: .plaintext
            )
        ) { client in
            try await body(Groupn_Spike_V1_Spike.Client(wrapping: client))
        }
    }
}
