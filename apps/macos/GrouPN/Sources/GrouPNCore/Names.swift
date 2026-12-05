import AgentContract

/// Display names for the contract's values, and the wording of its errors.
public enum Names {
    /// The profiles in the order every picker shows them.
    public static let profiles: [Profile] = [.lan, .internet, .full]

    public static func name(of profile: Profile) -> String {
        switch profile {
        case .lan: Strings.profileLan
        case .internet: Strings.profileInternet
        default: Strings.profileFull
        }
    }

    public static func name(of exit: Exit) -> String {
        exit == .cdn ? Strings.exitCdn : Strings.exitReality
    }

    /// Words an error the agent answered with, as the design's errors read.
    public static func describe(_ error: ResponseError) -> String {
        guard case .agent(let agent)? = error.kind else {
            return Strings.errorRefused
        }
        switch agent.kind {
        case .busy: return Strings.errorBusy
        case .agentFailure: return Strings.errorAgentFailure
        case .noProfile: return Strings.errorNoProfile
        case .notConnected: return Strings.errorNotConnected
        case .lanUnavailable(let lan):
            return Strings.errorLanUnavailable(name(of: lan.profile))
        case .serverUnreachable: return Strings.errorServerUnreachable
        case .exitUnavailable(let exit):
            return Strings.errorExitUnavailable(name(of: exit.exit))
        case .bundleNotRecognized: return Strings.errorNotABundle
        case .bundleForPhone(let phone): return Strings.errorBundleForPhone(phone.name)
        case .portInUse(let port):
            return port.by.isEmpty
                ? Strings.errorPortInUseUnknown(port.port)
                : Strings.errorPortInUse(port.port, port.by)
        case .ruleNotFound, nil: return Strings.errorRefused
        }
    }

    /// Words a call that failed below the contract.
    public static func describe(_ error: AgentCallError) -> String {
        switch error {
        case .unavailable: Strings.errorUnavailable
        case .fault: Strings.errorAgentFailure
        }
    }
}
