import CryptoKit
import Darwin
import Foundation
import GrouPNCore
import Synchronization
import Testing

struct SshTests {
    static let namespace = "groupn-admin-v1"

    static func field(_ bytes: [UInt8]) -> [UInt8] {
        SshWriter().string(bytes).bytes
    }

    static func field(_ text: String) -> [UInt8] {
        field(Array(text.utf8))
    }

    @Test func signedDataFollowsTheSshsigLayout() {
        let message = "GrouPN admin challenge v1\nnonce: abc\n"
        let expected = Array("SSHSIG".utf8)
            + Self.field(Self.namespace)
            + Self.field([UInt8]())
            + Self.field("sha512")
            + Self.field(Array(SHA512.hash(data: Data(message.utf8))))

        #expect(SshSignature.signedData(namespace: Self.namespace, message: message) == expected)
    }

    @Test func armorWrapsTheBlobAt70ColumnsBetweenTheMarkers() {
        let key = FakeSshAgent.ed25519
        let armored = SshSignature.armor(
            publicKey: key.blob,
            namespace: Self.namespace,
            signature: FakeSshAgent.signature
        )

        let lines = armored.split(separator: "\n", omittingEmptySubsequences: false)
        #expect(lines.first == "-----BEGIN SSH SIGNATURE-----")
        #expect(lines[lines.count - 2] == "-----END SSH SIGNATURE-----")
        #expect(lines.last == "", "the text ends with a line feed")
        #expect(!armored.contains("\r"))
        let body = lines[1..<lines.count - 2]
        #expect(body.allSatisfy { $0.count <= 70 })
        #expect(body.dropLast().allSatisfy { $0.count == 70 })

        let expected = Array("SSHSIG".utf8)
            + [0, 0, 0, 1]
            + Self.field(key.blob)
            + Self.field(Self.namespace)
            + Self.field([UInt8]())
            + Self.field("sha512")
            + Self.field(FakeSshAgent.signature)
        #expect(Data(base64Encoded: body.joined()).map(Array.init) == expected)
    }

    @Test func keysOtherThanEd25519AreLeftOut() {
        let rsa = SshWriter().string("ssh-rsa").string([1, 0, 1]).bytes
        #expect(SshKey.fromBlob(rsa, comment: "old") == nil)
        #expect(SshKey.fromBlob([0, 0], comment: "broken") == nil)

        let key = FakeSshAgent.ed25519
        #expect(key.algorithm == .ed25519)
        #expect(key.fingerprint.hasPrefix("SHA256:"))
        #expect(key.fingerprint.count == 7 + 43)
        #expect(FakeSshAgent.hardware.isSecurityKey)
    }

    @Test func theAgentListsOnlyKeysTheServerAccepts() async throws {
        let rsa = SshWriter().string("ssh-rsa").string([1, 0, 1]).bytes
        let answer = SshWriter()
            .byte(12)
            .uint32(2)
            .string(rsa)
            .string("old")
            .string(FakeSshAgent.ed25519.blob)
            .string("you@laptop-07")
            .bytes
        let connection = ScriptedConnection(reply: answer)
        let client = SshAgentClient { _ in connection }

        let keys = try await client.listKeys()

        #expect(keys.usable.map(\.comment) == ["you@laptop-07"])
        #expect(keys.others == 1)
        #expect(connection.written == [0, 0, 0, 1, 11])
    }

    @Test func aSignRequestNamesTheKeyAndDataWithNoFlags() async throws {
        let answer = SshWriter().byte(14).string(FakeSshAgent.signature).bytes
        let connection = ScriptedConnection(reply: answer)
        let client = SshAgentClient { _ in connection }
        let data: [UInt8] = [1, 2, 3]

        let signature = try await client.sign(data, with: FakeSshAgent.ed25519)

        #expect(signature == FakeSshAgent.signature)
        let request = SshWriter()
            .byte(13)
            .string(FakeSshAgent.ed25519.blob)
            .string(data)
            .uint32(0)
            .bytes
        #expect(connection.written == Self.field(request))
    }

    @Test func aRefusalOrAMissingAgentThrowsWithWhichItWas() async {
        let refusing = SshAgentClient { _ in ScriptedConnection(reply: [5]) }
        let refusal = SshAgentError("The SSH agent refused the request.", unavailable: false)
        await #expect(throws: refusal) {
            _ = try await refusing.sign([1], with: FakeSshAgent.ed25519)
        }

        let missing = SshAgentClient.socket(path: nil)
        do {
            _ = try await missing.listKeys()
            Issue.record("no agent answered, yet keys came back")
        } catch {
            #expect(error.unavailable)
        }

        let gone = FileManager.default.temporaryDirectory
            .appending(path: "groupn-no-agent-\(UUID().uuidString.prefix(8)).sock")
        do {
            _ = try await SshAgentClient.socket(path: gone.path(percentEncoded: false)).listKeys()
            Issue.record("no socket file, yet keys came back")
        } catch {
            #expect(error.unavailable)
        }
    }

    @Test func aRealSocketCarriesTheRequestAndTheAnswer() async throws {
        let path = FileManager.default.temporaryDirectory
            .appending(path: "groupn-agent-\(UUID().uuidString.prefix(8)).sock")
            .path(percentEncoded: false)
        let answer = SshWriter()
            .byte(12)
            .uint32(1)
            .string(FakeSshAgent.ed25519.blob)
            .string("you@laptop-07")
            .bytes
        let listener = try OneShotAgent(path: path, reply: answer)
        defer { listener.stop() }

        let keys = try await SshAgentClient.socket(path: path).listKeys()

        #expect(keys.usable == [FakeSshAgent.ed25519])
        #expect(await listener.received() == [0, 0, 0, 1, 11])
    }

    @Test func theSocketComesFromTheOptionThenTheEnvironment() {
        let environment = ["SSH_AUTH_SOCK": "/tmp/launchd/Listeners"]
        #expect(
            SshAgentSocket.resolve(
                arguments: ["GrouPN", "--ssh-agent-socket", "/tmp/test.sock"],
                environment: environment
            ) == "/tmp/test.sock"
        )
        #expect(
            SshAgentSocket.resolve(arguments: ["GrouPN"], environment: environment)
                == "/tmp/launchd/Listeners"
        )
        #expect(SshAgentSocket.resolve(arguments: ["GrouPN"], environment: [:]) == nil)
    }
}

/// A connection that answers one framed reply and keeps what was written.
final class ScriptedConnection: SshAgentConnection, Sendable {
    private let input: Mutex<[UInt8]>
    private let output = Mutex<[UInt8]>([])

    init(reply: [UInt8]) {
        input = Mutex(SshTests.field(reply))
    }

    var written: [UInt8] {
        output.withLock { $0 }
    }

    func write(_ bytes: [UInt8]) throws(SshAgentError) {
        output.withLock { $0 += bytes }
    }

    func read(_ count: Int) throws(SshAgentError) -> [UInt8] {
        let taken: [UInt8]? = input.withLock { buffer in
            guard buffer.count >= count else { return nil }
            let taken = Array(buffer.prefix(count))
            buffer.removeFirst(count)
            return taken
        }
        guard let taken else {
            throw SshAgentError("ended early", unavailable: false)
        }
        return taken
    }

    func close() {}
}

/// A Unix-socket listener that takes one connection, reads one request and sends one framed
/// reply, as an SSH agent does.
final class OneShotAgent: Sendable {
    private let descriptor: Int32
    private let path: String
    private let request = Mutex<[UInt8]?>(nil)

    init(path: String, reply: [UInt8]) throws {
        self.path = path
        descriptor = socket(AF_UNIX, SOCK_STREAM, 0)
        var address = sockaddr_un()
        address.sun_family = sa_family_t(AF_UNIX)
        address.sun_len = UInt8(MemoryLayout<sockaddr_un>.size)
        let pathBytes = Array(path.utf8)
        withUnsafeMutableBytes(of: &address.sun_path) { buffer in
            buffer.copyBytes(from: pathBytes)
            buffer[pathBytes.count] = 0
        }
        let bound = withUnsafePointer(to: &address) { pointer in
            pointer.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                bind(descriptor, $0, socklen_t(MemoryLayout<sockaddr_un>.size))
            }
        }
        guard bound == 0, listen(descriptor, 1) == 0 else {
            Darwin.close(descriptor)
            throw SshAgentError("could not listen", unavailable: true)
        }
        let frame = SshTests.field(reply)
        Thread.detachNewThread { [self] in
            let client = accept(descriptor, nil, nil)
            guard client >= 0 else { return }
            var buffer = [UInt8](repeating: 0, count: 5)
            let count = recv(client, &buffer, buffer.count, MSG_WAITALL)
            request.withLock { $0 = Array(buffer.prefix(max(count, 0))) }
            _ = frame.withUnsafeBytes { send(client, $0.baseAddress, $0.count, 0) }
            Darwin.close(client)
        }
    }

    /// The bytes the client sent, once it sent them.
    func received() async -> [UInt8]? {
        for _ in 0..<200 {
            if let bytes = request.withLock({ $0 }) {
                return bytes
            }
            try? await Task.sleep(for: .milliseconds(10))
        }
        return nil
    }

    func stop() {
        Darwin.close(descriptor)
        unlink(path)
    }
}
