import AgentContract

public typealias AgentStatus = Groupn_Agent_V1_AgentStatus
public typealias Profile = Groupn_Agent_V1_Profile
public typealias Exit = Groupn_Agent_V1_Exit
public typealias LocalService = Groupn_Agent_V1_LocalService
public typealias ServiceSpec = Groupn_Agent_V1_ServiceSpec
public typealias Transport = Groupn_Agent_V1_Transport
public typealias RoutingRule = Groupn_Agent_V1_RoutingRule
public typealias RuleList = Groupn_Agent_V1_RuleList
public typealias RuleLists = Groupn_Agent_V1_RuleLists
public typealias DomainMatch = Groupn_Agent_V1_DomainMatch
public typealias ExportedFile = Groupn_Agent_V1_ExportedFile
public typealias AdminAction = Groupn_Agent_V1_AdminAction
public typealias AdminOutcome = Groupn_Agent_V1_AdminOutcome
public typealias ApiError = Groupn_Agent_V1_ApiError
public typealias AuditEntry = Groupn_Agent_V1_AuditEntry
public typealias AuditLog = Groupn_Agent_V1_AuditLog
public typealias ServerSettings = Groupn_Agent_V1_ServerSettings
public typealias CdnSettings = Groupn_Agent_V1_CdnSettings
public typealias AccessLevel = Groupn_Agent_V1_AccessLevel
public typealias AppRule = Groupn_Agent_V1_AppRule
public typealias AppEnforcement = Groupn_Agent_V1_AppEnforcement
public typealias AdapterStatus = Groupn_Agent_V1_AdapterStatus
public typealias AdapterKind = Groupn_Agent_V1_AdapterKind
public typealias AdapterRule = Groupn_Agent_V1_AdapterRule
public typealias AdapterRuleKind = Groupn_Agent_V1_AdapterRuleKind
public typealias AdapterSkip = Groupn_Agent_V1_AdapterSkip
public typealias AdapterEnforcement = Groupn_Agent_V1_AdapterEnforcement
/// One app's own adapters, and how the status shows them (the contract's word is exception).
public typealias AppAdapters = Groupn_Agent_V1_AdapterException
public typealias AppAdaptersStatus = Groupn_Agent_V1_AdapterExceptionStatus
public typealias PreferredAdapter = Groupn_Agent_V1_PreferredAdapter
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

    /// Changes the profile: while up or down the tunnel restarts with it; while off it is the
    /// profile the next connect uses.
    func setProfile(_ profile: Profile) async throws(AgentCallError)
        -> Groupn_Agent_V1_SetProfileResponse

    /// Changes the exit route, the same way as `setProfile`.
    func setExit(_ exit: Exit) async throws(AgentCallError) -> Groupn_Agent_V1_SetExitResponse

    /// Lists the selected hub's peers with their presence, read from the server now.
    func listPeers() async throws(AgentCallError) -> Groupn_Agent_V1_ListPeersResponse

    /// Lists the peers of every connected hub, one entry per device (revision 27). It waits a few
    /// seconds at most for a slow hub.
    func listDevices() async throws(AgentCallError) -> Groupn_Agent_V1_ListDevicesResponse

    /// Lists the names this device and every hub's peers are reached by (revision 29). It asks no
    /// hub.
    func listPeerNames() async throws(AgentCallError) -> Groupn_Agent_V1_ListPeerNamesResponse

    /// Lists every announced service with the server's last reachability check.
    func listServices() async throws(AgentCallError) -> Groupn_Agent_V1_ListServicesResponse

    /// Lists the host numbers still free in the server's pool.
    func listFreeAddresses() async throws(AgentCallError)
        -> Groupn_Agent_V1_ListFreeAddressesResponse

    /// Moves this device to another host number. The agent answers once the tunnel is back on
    /// the new address and the server answers there, or the confirmation gave up.
    func requestAddress(_ host: UInt32) async throws(AgentCallError)
        -> Groupn_Agent_V1_RequestAddressResponse

    /// Lists the services on this device, announced or not.
    func listLocalServices() async throws(AgentCallError)
        -> Groupn_Agent_V1_ListLocalServicesResponse

    /// Replaces the services on this device. The agent saves them in any state and announces
    /// the announced ones once it reaches the server.
    func setLocalServices(_ services: [LocalService]) async throws(AgentCallError)
        -> Groupn_Agent_V1_SetLocalServicesResponse

    /// Reads both routing rule lists.
    func listRules() async throws(AgentCallError) -> Groupn_Agent_V1_ListRulesResponse

    /// Adds a rule at the end of a list; `match` applies to domains only. `through` is the id of
    /// the hub it goes through, or `nil` for the selected one (revision 24).
    func addRule(_ list: RuleList, _ value: String, _ match: DomainMatch, through: String?)
        async throws(AgentCallError) -> Groupn_Agent_V1_AddRuleResponse

    /// Replaces a rule: in place when it stays in its list, at the end of the other otherwise.
    /// `through` is the id of the hub it goes through now, empty for the selected one; `nil`
    /// leaves the rule's hub as it is (revision 24).
    func updateRule(
        _ rule: RoutingRule,
        _ list: RuleList,
        _ value: String,
        _ match: DomainMatch,
        through: String?
    ) async throws(AgentCallError) -> Groupn_Agent_V1_UpdateRuleResponse

    func removeRule(_ rule: RoutingRule) async throws(AgentCallError)
        -> Groupn_Agent_V1_RemoveRuleResponse

    /// Adds a rules file's new rules, or with `dryRun` only says what it would add.
    func importRules(_ content: [UInt8], dryRun: Bool) async throws(AgentCallError)
        -> Groupn_Agent_V1_ImportRulesResponse

    /// Both lists as a rules file, with the name to suggest.
    func exportRules() async throws(AgentCallError) -> Groupn_Agent_V1_ExportRulesResponse

    /// Describes a bundle file without importing it.
    func previewBundle(_ bundle: [UInt8]) async throws(AgentCallError)
        -> Groupn_Agent_V1_PreviewBundleResponse

    /// Imports a bundle file: the first hub, another one, or new keys for one already here.
    /// `name` names a hub it adds; with `nil` the agent keeps or makes a name (revision 23).
    func importBundle(_ bundle: [UInt8], startProfile: Profile, connect: Bool, name: String?)
        async throws(AgentCallError) -> Groupn_Agent_V1_ImportBundleResponse

    /// Connects the hub `id`; one that is not selected carries only its own LAN (revision 23).
    func connectProfile(_ id: String) async throws(AgentCallError)
        -> Groupn_Agent_V1_ConnectProfileResponse

    /// Disconnects the hub `id`, or stops its connect in progress (revision 23).
    func disconnectProfile(_ id: String) async throws(AgentCallError)
        -> Groupn_Agent_V1_DisconnectProfileResponse

    /// Makes the hub `id` the selected one, in the state it is in (revision 23).
    func selectProfile(_ id: String) async throws(AgentCallError)
        -> Groupn_Agent_V1_SelectProfileResponse

    /// Renames the hub `id` on this device; the agent adds a number to a taken name
    /// (revision 23).
    func renameProfile(_ id: String, name: String) async throws(AgentCallError)
        -> Groupn_Agent_V1_RenameProfileResponse

    /// Removes the hub `id` and its keys from this device (revision 23).
    func removeProfile(_ id: String) async throws(AgentCallError)
        -> Groupn_Agent_V1_RemoveProfileResponse

    /// Asks the server for a challenge bound to `action`: its text is what the admin key signs.
    /// The server refuses here, before any signature, what it can tell is wrong.
    func createAdminChallenge(_ action: AdminAction) async throws(AgentCallError)
        -> Groupn_Agent_V1_CreateAdminChallengeResponse

    /// Runs the challenge's action with the armored SSH signature over its text.
    func runAdminAction(nonce: String, signature: String) async throws(AgentCallError)
        -> Groupn_Agent_V1_RunAdminActionResponse

    /// Reads the admin audit log, newest first; the server answers only within 15 minutes of
    /// this device's own Unlock.
    func getAuditLog(limit: UInt32) async throws(AgentCallError)
        -> Groupn_Agent_V1_GetAuditLogResponse

    /// Reads the server's REALITY SNI and CDN fallback as they are now; the server answers only
    /// within 15 minutes of this device's own Unlock, as for the audit log.
    func getServerSettings() async throws(AgentCallError)
        -> Groupn_Agent_V1_GetServerSettingsResponse

    /// Builds a redacted diagnostics report for the user to save; `client` names this app and
    /// its version in the report's header.
    func exportDiagnostics(client: String) async throws(AgentCallError)
        -> Groupn_Agent_V1_ExportDiagnosticsResponse

    /// The agent's version and the contract revision it serves.
    func getAgentInfo() async throws(AgentCallError) -> Groupn_Agent_V1_GetAgentInfoResponse

    /// Whether automatic updates are on, the installed version, and how the last check and the
    /// last install ended (revision 10).
    func getUpdates() async throws(AgentCallError) -> Groupn_Agent_V1_GetUpdatesResponse

    /// Turns automatic updates on or off for this device (revision 10).
    func setAutoUpdate(_ enabled: Bool) async throws(AgentCallError)
        -> Groupn_Agent_V1_SetAutoUpdateResponse

    /// Lets this device and others on its LAN reach each other without the hub, or not
    /// (revision 26).
    func setLanDirect(_ enabled: Bool) async throws(AgentCallError)
        -> Groupn_Agent_V1_SetLanDirectResponse

    /// Checks for a newer release now; it returns at once and `getUpdates` shows how it went
    /// (revision 10).
    func checkForUpdates() async throws(AgentCallError) -> Groupn_Agent_V1_CheckForUpdatesResponse

    /// Sets this device's own level for a peer's service, or with `nil` clears it so the
    /// announced level applies again (revision 11). `profile` is the id of the one hub it is for;
    /// `nil` is every hub (revision 24).
    func setServiceLevel(
        peer: String,
        transport: Transport,
        port: UInt32,
        level: AccessLevel?,
        profile: String?
    ) async throws(AgentCallError) -> Groupn_Agent_V1_SetServiceLevelResponse

    /// Every stored adapter rule (revision 19).
    func listAdapterRules() async throws(AgentCallError)
        -> Groupn_Agent_V1_ListAdapterRulesResponse

    /// Sets an adapter's rule: preferred with a priority, or never (revision 19).
    func setAdapterRule(id: String, rule: AdapterRule) async throws(AgentCallError)
        -> Groupn_Agent_V1_SetAdapterRuleResponse

    /// Makes an adapter automatic again (revision 19).
    func clearAdapterRule(id: String) async throws(AgentCallError)
        -> Groupn_Agent_V1_ClearAdapterRuleResponse

    /// Every app's own adapters; an older agent answers that it does not know them (revision 28).
    func listAppAdapters() async throws(AgentCallError)
        -> Groupn_Agent_V1_ListAdapterExceptionsResponse

    /// Gives an app its own adapters, replacing the ones it has (revision 28).
    func setAppAdapters(_ wanted: AppAdapters) async throws(AgentCallError)
        -> Groupn_Agent_V1_SetAdapterExceptionResponse

    /// Has an app follow the device's order again (revision 28).
    func clearAppAdapters(app: String) async throws(AgentCallError)
        -> Groupn_Agent_V1_ClearAdapterExceptionResponse
}

/// A call that failed below the contract.
public enum AgentCallError: Error, Equatable {
    /// The agent does not answer: it is stopped, still starting, or went away.
    case unavailable(String)
    /// The agent is older than the call: it answered UNIMPLEMENTED.
    case unimplemented(String)
    /// The agent answered with any other fault.
    case fault(String)
}
