import AgentContract
import Foundation
import GRPCCore
import GRPCNIOTransportHTTP2Posix

/// The agent over its Unix socket, as M0.4 proved it: every call opens its own client, so a
/// restarted agent is found again with no connection backoff in the way.
public struct SocketAgentGateway: AgentGateway {
    /// How long a unary call may take before it counts as the agent not answering.
    static let callTimeout = Duration.seconds(30)
    /// An address change waits for the server, the tunnel's restart on the new address and up
    /// to 30 s of confirmation, so it gets longer than other calls.
    static let addressChangeTimeout = Duration.seconds(60)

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

    public func setProfile(_ profile: Profile) async throws(AgentCallError)
        -> Groupn_Agent_V1_SetProfileResponse
    {
        var request = Groupn_Agent_V1_SetProfileRequest()
        request.profile = profile
        return try await unary { [request] agent, options in
            try await agent.setProfile(request, options: options)
        }
    }

    public func setExit(_ exit: Exit) async throws(AgentCallError)
        -> Groupn_Agent_V1_SetExitResponse
    {
        var request = Groupn_Agent_V1_SetExitRequest()
        request.exit = exit
        return try await unary { [request] agent, options in
            try await agent.setExit(request, options: options)
        }
    }

    public func listPeers() async throws(AgentCallError) -> Groupn_Agent_V1_ListPeersResponse {
        try await unary { agent, options in
            try await agent.listPeers(Groupn_Agent_V1_ListPeersRequest(), options: options)
        }
    }

    public func listDevices() async throws(AgentCallError) -> Groupn_Agent_V1_ListDevicesResponse {
        try await unary { agent, options in
            try await agent.listDevices(Groupn_Agent_V1_ListDevicesRequest(), options: options)
        }
    }

    public func listPeerNames() async throws(AgentCallError)
        -> Groupn_Agent_V1_ListPeerNamesResponse
    {
        try await unary { agent, options in
            try await agent.listPeerNames(Groupn_Agent_V1_ListPeerNamesRequest(), options: options)
        }
    }

    public func listServices() async throws(AgentCallError)
        -> Groupn_Agent_V1_ListServicesResponse
    {
        try await unary { agent, options in
            try await agent.listServices(Groupn_Agent_V1_ListServicesRequest(), options: options)
        }
    }

    public func listFreeAddresses() async throws(AgentCallError)
        -> Groupn_Agent_V1_ListFreeAddressesResponse
    {
        try await unary { agent, options in
            try await agent.listFreeAddresses(
                Groupn_Agent_V1_ListFreeAddressesRequest(),
                options: options
            )
        }
    }

    public func requestAddress(_ host: UInt32) async throws(AgentCallError)
        -> Groupn_Agent_V1_RequestAddressResponse
    {
        var request = Groupn_Agent_V1_RequestAddressRequest()
        request.host = host
        return try await unary(timeout: Self.addressChangeTimeout) { [request] agent, options in
            try await agent.requestAddress(request, options: options)
        }
    }

    public func listLocalServices() async throws(AgentCallError)
        -> Groupn_Agent_V1_ListLocalServicesResponse
    {
        try await unary { agent, options in
            try await agent.listLocalServices(
                Groupn_Agent_V1_ListLocalServicesRequest(),
                options: options
            )
        }
    }

    public func setLocalServices(_ services: [LocalService]) async throws(AgentCallError)
        -> Groupn_Agent_V1_SetLocalServicesResponse
    {
        var request = Groupn_Agent_V1_SetLocalServicesRequest()
        request.services = services
        return try await unary { [request] agent, options in
            try await agent.setLocalServices(request, options: options)
        }
    }

    public func listRules() async throws(AgentCallError) -> Groupn_Agent_V1_ListRulesResponse {
        try await unary { agent, options in
            try await agent.listRules(Groupn_Agent_V1_ListRulesRequest(), options: options)
        }
    }

    public func addRule(
        _ list: RuleList,
        _ value: String,
        _ match: DomainMatch,
        through: String?
    ) async throws(AgentCallError) -> Groupn_Agent_V1_AddRuleResponse {
        var request = Groupn_Agent_V1_AddRuleRequest()
        request.list = list
        request.value = value
        request.domainMatch = match
        if let through {
            request.profile = through
        }
        return try await unary { [request] agent, options in
            try await agent.addRule(request, options: options)
        }
    }

    public func updateRule(
        _ rule: RoutingRule,
        _ list: RuleList,
        _ value: String,
        _ match: DomainMatch,
        through: String?
    ) async throws(AgentCallError) -> Groupn_Agent_V1_UpdateRuleResponse {
        var request = Groupn_Agent_V1_UpdateRuleRequest()
        request.rule = rule
        request.list = list
        request.value = value
        request.domainMatch = match
        if let through {
            request.profile = through
        }
        return try await unary { [request] agent, options in
            try await agent.updateRule(request, options: options)
        }
    }

    public func removeRule(_ rule: RoutingRule) async throws(AgentCallError)
        -> Groupn_Agent_V1_RemoveRuleResponse
    {
        var request = Groupn_Agent_V1_RemoveRuleRequest()
        request.rule = rule
        return try await unary { [request] agent, options in
            try await agent.removeRule(request, options: options)
        }
    }

    public func importRules(_ content: [UInt8], dryRun: Bool) async throws(AgentCallError)
        -> Groupn_Agent_V1_ImportRulesResponse
    {
        var request = Groupn_Agent_V1_ImportRulesRequest()
        request.content = Data(content)
        request.dryRun = dryRun
        return try await unary { [request] agent, options in
            try await agent.importRules(request, options: options)
        }
    }

    public func exportRules() async throws(AgentCallError) -> Groupn_Agent_V1_ExportRulesResponse {
        try await unary { agent, options in
            try await agent.exportRules(Groupn_Agent_V1_ExportRulesRequest(), options: options)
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

    public func importBundle(
        _ bundle: [UInt8],
        startProfile: Profile,
        connect: Bool,
        name: String?
    ) async throws(AgentCallError) -> Groupn_Agent_V1_ImportBundleResponse {
        var request = Groupn_Agent_V1_ImportBundleRequest()
        request.bundle = Data(bundle)
        request.startProfile = startProfile
        request.connect = connect
        if let name {
            request.name = name
        }
        return try await unary { [request] agent, options in
            try await agent.importBundle(request, options: options)
        }
    }

    public func connectProfile(_ id: String) async throws(AgentCallError)
        -> Groupn_Agent_V1_ConnectProfileResponse
    {
        var request = Groupn_Agent_V1_ConnectProfileRequest()
        request.profile = id
        return try await unary { [request] agent, options in
            try await agent.connectProfile(request, options: options)
        }
    }

    public func disconnectProfile(_ id: String) async throws(AgentCallError)
        -> Groupn_Agent_V1_DisconnectProfileResponse
    {
        var request = Groupn_Agent_V1_DisconnectProfileRequest()
        request.profile = id
        return try await unary { [request] agent, options in
            try await agent.disconnectProfile(request, options: options)
        }
    }

    public func selectProfile(_ id: String) async throws(AgentCallError)
        -> Groupn_Agent_V1_SelectProfileResponse
    {
        var request = Groupn_Agent_V1_SelectProfileRequest()
        request.profile = id
        return try await unary { [request] agent, options in
            try await agent.selectProfile(request, options: options)
        }
    }

    public func renameProfile(_ id: String, name: String) async throws(AgentCallError)
        -> Groupn_Agent_V1_RenameProfileResponse
    {
        var request = Groupn_Agent_V1_RenameProfileRequest()
        request.profile = id
        request.name = name
        return try await unary { [request] agent, options in
            try await agent.renameProfile(request, options: options)
        }
    }

    public func removeProfile(_ id: String) async throws(AgentCallError)
        -> Groupn_Agent_V1_RemoveProfileResponse
    {
        var request = Groupn_Agent_V1_RemoveProfileRequest()
        request.profile = id
        return try await unary { [request] agent, options in
            try await agent.removeProfile(request, options: options)
        }
    }

    public func createAdminChallenge(_ action: AdminAction) async throws(AgentCallError)
        -> Groupn_Agent_V1_CreateAdminChallengeResponse
    {
        var request = Groupn_Agent_V1_CreateAdminChallengeRequest()
        request.action = action
        return try await unary { [request] agent, options in
            try await agent.createAdminChallenge(request, options: options)
        }
    }

    public func runAdminAction(nonce: String, signature: String) async throws(AgentCallError)
        -> Groupn_Agent_V1_RunAdminActionResponse
    {
        var request = Groupn_Agent_V1_RunAdminActionRequest()
        request.nonce = nonce
        request.signature = signature
        return try await unary { [request] agent, options in
            try await agent.runAdminAction(request, options: options)
        }
    }

    public func getAuditLog(limit: UInt32) async throws(AgentCallError)
        -> Groupn_Agent_V1_GetAuditLogResponse
    {
        var request = Groupn_Agent_V1_GetAuditLogRequest()
        request.limit = limit
        return try await unary { [request] agent, options in
            try await agent.getAuditLog(request, options: options)
        }
    }

    public func getServerSettings() async throws(AgentCallError)
        -> Groupn_Agent_V1_GetServerSettingsResponse
    {
        try await unary { agent, options in
            try await agent.getServerSettings(
                Groupn_Agent_V1_GetServerSettingsRequest(),
                options: options
            )
        }
    }

    public func exportDiagnostics(client: String) async throws(AgentCallError)
        -> Groupn_Agent_V1_ExportDiagnosticsResponse
    {
        var request = Groupn_Agent_V1_ExportDiagnosticsRequest()
        request.client = client
        return try await unary { [request] agent, options in
            try await agent.exportDiagnostics(request, options: options)
        }
    }

    public func getAgentInfo() async throws(AgentCallError)
        -> Groupn_Agent_V1_GetAgentInfoResponse
    {
        try await unary { agent, options in
            try await agent.getAgentInfo(Groupn_Agent_V1_GetAgentInfoRequest(), options: options)
        }
    }

    public func getUpdates() async throws(AgentCallError) -> Groupn_Agent_V1_GetUpdatesResponse {
        try await unary { agent, options in
            try await agent.getUpdates(Groupn_Agent_V1_GetUpdatesRequest(), options: options)
        }
    }

    public func setAutoUpdate(_ enabled: Bool) async throws(AgentCallError)
        -> Groupn_Agent_V1_SetAutoUpdateResponse
    {
        var request = Groupn_Agent_V1_SetAutoUpdateRequest()
        request.enabled = enabled
        return try await unary { [request] agent, options in
            try await agent.setAutoUpdate(request, options: options)
        }
    }

    public func setLanDirect(_ enabled: Bool) async throws(AgentCallError)
        -> Groupn_Agent_V1_SetLanDirectResponse
    {
        var request = Groupn_Agent_V1_SetLanDirectRequest()
        request.enabled = enabled
        return try await unary { [request] agent, options in
            try await agent.setLanDirect(request, options: options)
        }
    }

    public func checkForUpdates() async throws(AgentCallError)
        -> Groupn_Agent_V1_CheckForUpdatesResponse
    {
        try await unary { agent, options in
            try await agent.checkForUpdates(
                Groupn_Agent_V1_CheckForUpdatesRequest(),
                options: options
            )
        }
    }

    public func setServiceLevel(
        peer: String,
        transport: Transport,
        port: UInt32,
        level: AccessLevel?,
        profile: String?
    ) async throws(AgentCallError) -> Groupn_Agent_V1_SetServiceLevelResponse {
        var request = Groupn_Agent_V1_SetServiceLevelRequest()
        request.peer = peer
        request.transport = transport
        request.port = port
        if let level {
            request.level = level
        }
        if let profile {
            request.profile = profile
        }
        return try await unary { [request] agent, options in
            try await agent.setServiceLevel(request, options: options)
        }
    }

    public func listAdapterRules() async throws(AgentCallError)
        -> Groupn_Agent_V1_ListAdapterRulesResponse
    {
        try await unary { agent, options in
            try await agent.listAdapterRules(
                Groupn_Agent_V1_ListAdapterRulesRequest(),
                options: options
            )
        }
    }

    public func setAdapterRule(id: String, rule: AdapterRule) async throws(AgentCallError)
        -> Groupn_Agent_V1_SetAdapterRuleResponse
    {
        var request = Groupn_Agent_V1_SetAdapterRuleRequest()
        request.id = id
        request.rule = rule
        return try await unary { [request] agent, options in
            try await agent.setAdapterRule(request, options: options)
        }
    }

    public func clearAdapterRule(id: String) async throws(AgentCallError)
        -> Groupn_Agent_V1_ClearAdapterRuleResponse
    {
        var request = Groupn_Agent_V1_ClearAdapterRuleRequest()
        request.id = id
        return try await unary { [request] agent, options in
            try await agent.clearAdapterRule(request, options: options)
        }
    }

    public func listAppAdapters() async throws(AgentCallError)
        -> Groupn_Agent_V1_ListAdapterExceptionsResponse
    {
        try await unary { agent, options in
            try await agent.listAdapterExceptions(
                Groupn_Agent_V1_ListAdapterExceptionsRequest(),
                options: options
            )
        }
    }

    public func setAppAdapters(_ wanted: AppAdapters) async throws(AgentCallError)
        -> Groupn_Agent_V1_SetAdapterExceptionResponse
    {
        var request = Groupn_Agent_V1_SetAdapterExceptionRequest()
        request.exception = wanted
        return try await unary { [request] agent, options in
            try await agent.setAdapterException(request, options: options)
        }
    }

    public func clearAppAdapters(app: String) async throws(AgentCallError)
        -> Groupn_Agent_V1_ClearAdapterExceptionResponse
    {
        var request = Groupn_Agent_V1_ClearAdapterExceptionRequest()
        request.app = app
        return try await unary { [request] agent, options in
            try await agent.clearAdapterException(request, options: options)
        }
    }

    private typealias Agent = Groupn_Agent_V1_Agent.Client<HTTP2ClientTransport.Posix>

    private func unary<Response: Sendable>(
        timeout: Duration = Self.callTimeout,
        _ call: @Sendable (Agent, CallOptions) async throws -> Response
    ) async throws(AgentCallError) -> Response {
        var options = CallOptions.defaults
        options.timeout = timeout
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

    /// Unavailable, a missed deadline and a cancelled call mean the agent is away; unimplemented
    /// means an agent older than the call; any other code is a fault.
    static func translate(_ error: RPCError) -> AgentCallError {
        switch error.code {
        case .unavailable, .deadlineExceeded, .cancelled:
            .unavailable(error.message)
        case .unimplemented:
            .unimplemented(error.message)
        default:
            .fault(error.message)
        }
    }
}
