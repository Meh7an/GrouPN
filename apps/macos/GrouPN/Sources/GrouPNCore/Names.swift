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

    /// "10.66.0.22", or the host number when the agent left the address out.
    public static func name(of host: Groupn_Agent_V1_OverlayHost) -> String {
        host.address.isEmpty ? String(host.number) : host.address
    }

    /// Words an error the agent answered with, as the design's errors read.
    public static func describe(_ error: ResponseError) -> String {
        switch error.kind {
        case .agent(let agent): describe(agent)
        case .server(let server): describe(server)
        case .invalid(let invalid):
            if case .appID? = invalid.problem {
                Strings.ruleAppInvalid
            } else {
                Strings.errorRuleInvalid(problem(with: invalid))
            }
        case .rule(let rule):
            switch rule.kind {
            case .alreadyInList(let taken):
                Strings.ruleAlreadyInOther(
                    RuleText.value(of: taken.rule),
                    RuleText.listName(taken.list)
                )
            case nil: Strings.errorRefused
            }
        case nil: Strings.errorRefused
        }
    }

    /// What is wrong with a rule's value, short, as the import preview lists it: "not a valid
    /// address".
    public static func problem(with error: Groupn_Agent_V1_ValidationError) -> String {
        switch error.problem {
        case .address: Strings.skipAddress
        case .hostBitsSet(let range): Strings.skipHostBits(range.network)
        case .zeroPrefix: Strings.skipZeroPrefix
        case .domain: Strings.skipDomain
        case .ports: Strings.skipPorts
        case .ruleListHeader: Strings.skipHeader
        case .ruleOutsideList: Strings.skipOutsideList
        case .appID: Strings.skipApp
        case .adapterID: Strings.skipAdapter
        case .adapterLine: Strings.skipAdapterLine
        default: Strings.skipInvalid
        }
    }

    private static func describe(_ error: Groupn_Agent_V1_ApiError) -> String {
        switch error.code {
        case .addressTaken(let taken):
            Strings.errorAddressTaken(name(of: taken.host), taken.by)
        case .poolFull: Strings.errorPoolFull
        case .adminOnly: Strings.errorAdminOnly
        case .notAPeer: Strings.errorNotAPeer
        case .invalid(let invalid): Strings.errorServerInvalid(invalid.message)
        case .nameTaken(let taken): Strings.errorNameTaken(taken.name)
        case .peerNotFound(let missing): Strings.errorPeerNotFound(missing.name)
        case .keyNotAdmin: Strings.errorKeyNotAdmin
        case .signatureInvalid: Strings.errorSignatureInvalid
        case .challengeExpired, .challengeUsed, .challengeUnknown: Strings.errorChallengeSpent
        default: Strings.errorRefused
        }
    }

    private static func describe(_ agent: Groupn_Agent_V1_AgentError) -> String {
        switch agent.kind {
        case .busy: return Strings.errorBusy
        // What the agent could not do, in its own sentence where it has one.
        case .agentFailure(let failure):
            return failure.detail.isEmpty ? Strings.errorAgentFailure : failure.detail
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
        case .ruleNotFound: return Strings.errorRuleNotFound
        case .serviceNotFound: return Strings.errorServiceNotFound
        case .profileNotFound: return Strings.errorHubGone
        // The Hubs page names both hubs of a conflict itself, from the status.
        case .profileConflict(let conflict): return conflict.detail
        case nil: return Strings.errorRefused
        }
    }

    /// Words a call that failed below the contract.
    public static func describe(_ error: AgentCallError) -> String {
        switch error {
        case .unavailable: Strings.errorUnavailable
        case .fault, .unimplemented: Strings.errorAgentFailure
        }
    }
}
