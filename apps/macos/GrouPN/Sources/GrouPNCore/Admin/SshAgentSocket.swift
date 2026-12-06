import Foundation

/// Which Unix socket admin mode finds the SSH agent on.
public enum SshAgentSocket {
    /// The command-line option that names the socket, such as a throwaway agent's.
    public static let option = "--ssh-agent-socket"

    /// The variable OpenSSH names its agent with. An app opened from Finder gets launchd's, the
    /// macOS ssh-agent, not the one a shell profile sets.
    public static let environmentVariable = "SSH_AUTH_SOCK"

    /// Picks the socket: `--ssh-agent-socket PATH`, then `SSH_AUTH_SOCK`; nil when neither is
    /// set.
    public static func resolve(arguments: [String], environment: [String: String]) -> String? {
        let fromArguments = arguments.firstIndex(of: option)
            .flatMap { index in index + 1 < arguments.count ? arguments[index + 1] : nil }
        let named = (fromArguments ?? environment[environmentVariable] ?? "")
            .trimmingCharacters(in: .whitespaces)
        return named.isEmpty ? nil : named
    }

    /// The socket for this process: its arguments and its environment.
    public static func forThisProcess() -> String? {
        resolve(arguments: CommandLine.arguments, environment: ProcessInfo.processInfo.environment)
    }
}
