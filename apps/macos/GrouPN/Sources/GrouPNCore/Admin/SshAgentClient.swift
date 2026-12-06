import Darwin
import Foundation

/// No SSH agent answered, or it refused a request.
public struct SshAgentError: Error, Equatable {
    public let message: String
    /// True when no agent answered at all, rather than one refusing.
    public let unavailable: Bool

    public init(_ message: String, unavailable: Bool) {
        self.message = message
        self.unavailable = unavailable
    }
}

/// The agent's keys: those the server can accept, in the agent's order, and how many others
/// it holds (RSA, ECDSA and the rest).
public struct SshAgentKeys: Sendable, Equatable {
    public var usable: [SshKey]
    public var others: Int

    public init(usable: [SshKey], others: Int) {
        self.usable = usable
        self.others = others
    }
}

/// The SSH agent as admin mode uses it: list its keys, and have one sign.
public protocol SshAgent: Sendable {
    func listKeys() async throws(SshAgentError) -> SshAgentKeys

    /// Has the agent sign `data` with `key` and returns its signature blob. A security key
    /// waits for a touch first.
    func sign(_ data: [UInt8], with key: SshKey) async throws(SshAgentError) -> [UInt8]
}

/// One connection to an SSH agent. Its calls block, so the client runs them off the main
/// actor.
public protocol SshAgentConnection {
    func write(_ bytes: [UInt8]) throws(SshAgentError)
    /// Reads exactly `count` bytes.
    func read(_ count: Int) throws(SshAgentError) -> [UInt8]
    func close()
}

/// The SSH agent protocol (draft-miller-ssh-agent), one request per connection.
public struct SshAgentClient: SshAgent {
    /// Opens a connection whose reads and writes give up after the timeout.
    public typealias Open = @Sendable (Duration) throws(SshAgentError) -> any SshAgentConnection

    private static let failure: UInt8 = 5
    private static let requestIdentities: UInt8 = 11
    private static let identitiesAnswer: UInt8 = 12
    private static let signRequest: UInt8 = 13
    private static let signResponse: UInt8 = 14
    private static let maxReply: UInt32 = 256 * 1024
    private static let listTimeout = Duration.seconds(5)
    /// A security key waits for a touch, and the challenge lives 60 s on the server.
    private static let signTimeout = Duration.seconds(50)

    private let open: Open

    public init(open: @escaping Open) {
        self.open = open
    }

    /// A client for the agent on the Unix socket at `path`; with no path, no agent answers.
    public static func socket(path: String?) -> SshAgentClient {
        SshAgentClient { timeout throws(SshAgentError) in
            guard let path, !path.isEmpty else {
                throw SshAgentError("No SSH agent socket is set.", unavailable: true)
            }
            return try UnixSocketConnection(path: path, timeout: timeout)
        }
    }

    public func listKeys() async throws(SshAgentError) -> SshAgentKeys {
        let reply = try await request([Self.requestIdentities], timeout: Self.listTimeout)
        return try Self.parse(reply, Self.identitiesAnswer) { reader throws(SshFormatError) in
            let count = try reader.uint32()
            var keys = SshAgentKeys(usable: [], others: 0)
            for _ in 0..<count {
                let blob = try reader.string()
                let comment = try reader.text()
                if let key = SshKey.fromBlob(blob, comment: comment) {
                    keys.usable.append(key)
                } else {
                    keys.others += 1
                }
            }
            return keys
        }
    }

    public func sign(_ data: [UInt8], with key: SshKey) async throws(SshAgentError) -> [UInt8] {
        let message = SshWriter()
            .byte(Self.signRequest)
            .string(key.blob)
            .string(data)
            .uint32(0)
            .bytes
        let reply = try await request(message, timeout: Self.signTimeout)
        return try Self.parse(reply, Self.signResponse) { reader throws(SshFormatError) in
            try reader.string()
        }
    }

    private static func parse<Value>(
        _ reply: [UInt8],
        _ type: UInt8,
        _ read: (inout SshReader) throws(SshFormatError) -> Value
    ) throws(SshAgentError) -> Value {
        guard reply.first == type else {
            throw SshAgentError(
                reply.first == failure
                    ? "The SSH agent refused the request."
                    : "The SSH agent answered oddly.",
                unavailable: false
            )
        }
        var reader = SshReader(Array(reply.dropFirst()))
        do {
            return try read(&reader)
        } catch {
            throw SshAgentError(error.message, unavailable: false)
        }
    }

    private func request(_ message: [UInt8], timeout: Duration) async throws(SshAgentError)
        -> [UInt8]
    {
        let open = self.open
        let result = await withCheckedContinuation { continuation in
            DispatchQueue.global(qos: .userInitiated).async {
                continuation.resume(
                    returning: Result { () throws(SshAgentError) in
                        try Self.exchange(message, over: try open(timeout))
                    }
                )
            }
        }
        return try result.get()
    }

    private static func exchange(_ message: [UInt8], over connection: any SshAgentConnection)
        throws(SshAgentError) -> [UInt8]
    {
        defer { connection.close() }
        try connection.write(SshWriter().string(message).bytes)
        let length = try connection.read(4).reduce(0) { $0 << 8 | UInt32($1) }
        guard length > 0, length <= maxReply else {
            throw SshAgentError("The SSH agent answered oddly.", unavailable: false)
        }
        return try connection.read(Int(length))
    }
}

/// A blocking Unix-socket connection with send and receive timeouts.
final class UnixSocketConnection: SshAgentConnection {
    private let descriptor: Int32

    init(path: String, timeout: Duration) throws(SshAgentError) {
        var address = sockaddr_un()
        let pathBytes = Array(path.utf8)
        guard pathBytes.count < MemoryLayout.size(ofValue: address.sun_path) else {
            throw SshAgentError("The SSH agent socket path is too long.", unavailable: true)
        }
        address.sun_family = sa_family_t(AF_UNIX)
        address.sun_len = UInt8(MemoryLayout<sockaddr_un>.size)
        withUnsafeMutableBytes(of: &address.sun_path) { buffer in
            buffer.copyBytes(from: pathBytes)
            buffer[pathBytes.count] = 0
        }
        descriptor = socket(AF_UNIX, SOCK_STREAM, 0)
        guard descriptor >= 0 else {
            throw Self.error(unavailable: true)
        }
        let seconds = timeout.components.seconds
        var time = timeval(tv_sec: Int(seconds), tv_usec: 0)
        var on: Int32 = 1
        let timeSize = socklen_t(MemoryLayout<timeval>.size)
        setsockopt(descriptor, SOL_SOCKET, SO_RCVTIMEO, &time, timeSize)
        setsockopt(descriptor, SOL_SOCKET, SO_SNDTIMEO, &time, timeSize)
        // A write to an agent that went away must fail, not end the app with SIGPIPE.
        setsockopt(descriptor, SOL_SOCKET, SO_NOSIGPIPE, &on, socklen_t(MemoryLayout<Int32>.size))
        let connected = withUnsafePointer(to: &address) { pointer in
            pointer.withMemoryRebound(to: sockaddr.self, capacity: 1) { socketAddress in
                connect(descriptor, socketAddress, socklen_t(MemoryLayout<sockaddr_un>.size))
            }
        }
        guard connected == 0 else {
            let failed = Self.error(unavailable: true)
            Darwin.close(descriptor)
            throw failed
        }
    }

    func write(_ bytes: [UInt8]) throws(SshAgentError) {
        var sent = 0
        while sent < bytes.count {
            let count = bytes[sent...].withUnsafeBytes { buffer in
                send(descriptor, buffer.baseAddress, buffer.count, 0)
            }
            if count < 0 {
                if errno == EINTR {
                    continue
                }
                throw Self.error(unavailable: false)
            }
            sent += count
        }
    }

    func read(_ count: Int) throws(SshAgentError) -> [UInt8] {
        var bytes = [UInt8](repeating: 0, count: count)
        var received = 0
        while received < count {
            let got = bytes[received...].withUnsafeMutableBytes { buffer in
                recv(descriptor, buffer.baseAddress, buffer.count, 0)
            }
            if got == 0 {
                throw SshAgentError("The SSH agent closed the connection.", unavailable: false)
            }
            if got < 0 {
                if errno == EINTR {
                    continue
                }
                throw Self.error(unavailable: false)
            }
            received += got
        }
        return bytes
    }

    func close() {
        Darwin.close(descriptor)
    }

    private static func error(unavailable: Bool) -> SshAgentError {
        SshAgentError(String(cString: strerror(errno)), unavailable: unavailable)
    }
}
