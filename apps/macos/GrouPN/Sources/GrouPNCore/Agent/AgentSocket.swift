import Foundation

/// Which Unix socket the app finds the agent on.
public enum AgentSocket {
    /// The socket used when nothing else names one: the agent service's (M3.1). Its folder is
    /// root:_groupn 0750, so the user must be in `_groupn`.
    public static let defaultPath = "/var/run/groupn/agent.sock"

    /// The word that names the fake agent's socket: `--agent-socket fake`.
    public static let fakeAgentName = "fake"

    /// The fake agent's socket file in the temporary folder, as `fake-agent` makes it.
    public static let fakeAgentFile = "groupn-fake-agent.sock"

    /// The command-line option that names the socket.
    public static let option = "--agent-socket"

    /// The environment variable that names the socket.
    public static let environmentVariable = "GROUPN_AGENT_SOCKET"

    /// Picks the socket: `--agent-socket PATH`, then `GROUPN_AGENT_SOCKET`, then `defaultPath`.
    /// `fake` stands for the fake agent's socket in `temporaryDirectory`.
    public static func resolve(
        arguments: [String],
        environment: [String: String],
        temporaryDirectory: URL
    ) -> String {
        let fromArguments = arguments.firstIndex(of: option)
            .flatMap { index in index + 1 < arguments.count ? arguments[index + 1] : nil }
        let named = (fromArguments ?? environment[environmentVariable] ?? "")
            .trimmingCharacters(in: .whitespaces)
        if named.isEmpty {
            return defaultPath
        }
        if named == fakeAgentName {
            return temporaryDirectory.appending(path: fakeAgentFile).path(percentEncoded: false)
        }
        return named
    }

    /// The socket for this process: its arguments, its environment and `$TMPDIR`.
    public static func forThisProcess() -> String {
        resolve(
            arguments: CommandLine.arguments,
            environment: ProcessInfo.processInfo.environment,
            temporaryDirectory: FileManager.default.temporaryDirectory
        )
    }
}
