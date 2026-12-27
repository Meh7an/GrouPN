import AgentContract
import Foundation
import GrouPNCore
import SwiftProtobuf
import Synchronization
import Testing

/// An agent in memory: tests push statuses and set each call's answer.
final class FakeGateway: AgentGateway {
    struct State {
        var stream = AsyncThrowingStream<AgentStatus, any Error>.makeStream()
        var unavailable = false
        var watches = 0
        var connects = 0
        var disconnects = 0
        var previews = 0
        var lastImport: (profile: Profile, connect: Bool, name: String?)?
        /// Each change to the hubs as "select hub-1", "rename hub-1 berlin".
        var hubCalls: [String] = []
        /// Answers a change to the hubs with its refusal, or nil once done; a reply that waits
        /// keeps the change in flight.
        var hubReply: Reply<ResponseError?> = { nil }
        var connectReply: @Sendable () throws(AgentCallError) -> Groupn_Agent_V1_ConnectResponse = {
            .with { $0.done = Groupn_Agent_V1_Done() }
        }
        var disconnectReply: @Sendable () -> Groupn_Agent_V1_DisconnectResponse = {
            .with { $0.done = Groupn_Agent_V1_Done() }
        }
        var previewReply: @Sendable () throws(AgentCallError)
            -> Groupn_Agent_V1_PreviewBundleResponse = {
                .with { $0.summary = Bundles.node() }
            }
        var importReply: @Sendable () -> Groupn_Agent_V1_ImportBundleResponse = {
            .with { $0.summary = Bundles.node() }
        }
        var profilesSet: [Profile] = []
        var exitsSet: [Exit] = []
        /// Answers SetProfile; a reply that waits keeps the switch in flight.
        var setProfileReply: Reply<Groupn_Agent_V1_SetProfileResponse> = {
            .with { $0.done = Groupn_Agent_V1_Done() }
        }
        var setExitReply: Reply<Groupn_Agent_V1_SetExitResponse> = {
            .with { $0.done = Groupn_Agent_V1_Done() }
        }
        var peerReads = 0
        var serviceReads = 0
        /// Answers ListPeers; a reply that waits keeps the read in flight.
        var peersReply: Reply<Groupn_Agent_V1_ListPeersResponse> = {
            .with { $0.peers = SampleLan.peers() }
        }
        var deviceReads = 0
        /// Answers ListDevices; by default as an agent older than the call.
        var devicesReply: Reply<Groupn_Agent_V1_ListDevicesResponse> = {
            () throws(AgentCallError) in throw .unimplemented("")
        }
        var servicesReply: Reply<Groupn_Agent_V1_ListServicesResponse> = {
            .with { $0.services = SampleLan.services() }
        }
        var freeReply: Reply<Groupn_Agent_V1_ListFreeAddressesResponse> = {
            .with { $0.free = Device.free(2, 3, 30, 31) }
        }
        var addressesRequested: [UInt32] = []
        /// Answers RequestAddress for the host asked for.
        var addressReply: @Sendable (UInt32) async throws(AgentCallError)
            -> Groupn_Agent_V1_RequestAddressResponse = { host in
                .with { $0.lease = Device.lease(host) }
            }
        var localReads = 0
        var localReply: Reply<Groupn_Agent_V1_ListLocalServicesResponse> = {
            .with { $0.services = Device.sample() }
        }
        var localSaves: [[LocalService]] = []
        /// Answers SetLocalServices; by default it saves the list as sent.
        var setLocalReply: @Sendable ([LocalService]) async throws(AgentCallError)
            -> Groupn_Agent_V1_SetLocalServicesResponse = { services in
                .with { $0.services.services = services }
            }
        /// The lists ListRules answers; the rule calls change them as the agent would.
        var rules = SampleRules.lists()
        /// Answers a rule change instead of making it, such as a refusal.
        var ruleRefusal: ResponseError?
        var ruleReads = 0
        /// While set, ListRules fails as with no agent on the socket.
        var rulesUnavailable = false
        /// Each rule change as "add always example.com", "remove 198.51.100.7", with "via hub-1"
        /// when it sends a hub.
        var ruleChanges: [String] = []
        /// Answers ImportRules for the content and the dry-run flag.
        var importRulesReply: @Sendable ([UInt8], Bool) -> Groupn_Agent_V1_ImportRulesResponse = {
            _, _ in .with { $0.report.added = Groupn_Agent_V1_RuleCounts() }
        }
        var ruleImports: [(content: [UInt8], dryRun: Bool)] = []
        var exportRulesReply = Groupn_Agent_V1_ExportRulesResponse.with {
            $0.file.name = "groupn-rules.txt"
        }
        /// Answers CreateAdminChallenge for the action and how many were asked for; by default
        /// a challenge numbered in order.
        var challengeReply: @Sendable (AdminAction, Int)
            -> Groupn_Agent_V1_CreateAdminChallengeResponse = Admins.challenge
        /// Answers RunAdminAction for the challenge's action; by default it ran.
        var runReply: @Sendable (AdminAction) -> Groupn_Agent_V1_RunAdminActionResponse = {
            action in .with { $0.outcome = Admins.outcome(action) }
        }
        /// Runs before RunAdminAction answers.
        var beforeRun: @Sendable () async -> Void = {}
        var auditReply: @Sendable () -> Groupn_Agent_V1_GetAuditLogResponse = {
            .with { $0.log = AuditLog() }
        }
        var settingsReads = 0
        var settingsReply: @Sendable () -> Groupn_Agent_V1_GetServerSettingsResponse = {
            .with { $0.settings = Admins.settings(cdn: nil) }
        }
        /// Every challenge asked for, in order.
        var challenges: [AdminAction] = []
        /// Each run's nonce and signature, in order.
        var runs: [(nonce: String, signature: String)] = []
        var openChallenges: [String: AdminAction] = [:]
        /// The client each ExportDiagnostics named, in order.
        var diagnosticsClients: [String] = []
        /// Answers ExportDiagnostics; a reply that waits keeps the export in flight.
        var diagnosticsReply: Reply<Groupn_Agent_V1_ExportDiagnosticsResponse> = {
            .with {
                $0.report.fileName = "GrouPN-diagnostics-20261128-0930.txt"
                $0.report.text = "GrouPN diagnostics\n"
            }
        }
        var agentInfo = Groupn_Agent_V1_AgentInfo.with {
            $0.version = "0.1.0"
            $0.contractRevision = 9
        }
        /// The state GetUpdates answers; SetAutoUpdate changes it as the agent would.
        var updates = SampleUpdates.upToDate()
        /// While set, the update calls fail with it, such as UNIMPLEMENTED from an older agent.
        var updatesFault: AgentCallError?
        var updatesReads = 0
        var autoUpdatesSet: [Bool] = []
        var lanDirectSet: [Bool] = []
        /// Answers SetLanDirect; by default it is done.
        var lanDirectReply: Reply<Groupn_Agent_V1_SetLanDirectResponse> = {
            .with { $0.done = Groupn_Agent_V1_Done() }
        }
        var updateChecks = 0
        /// What Check Now finds, and how many reads after it still answer the old state.
        var checkFinds: (lag: Int, updates: Updates)?
        var pendingCheck: (lag: Int, updates: Updates)?
        /// Each SetServiceLevel as "desk-01 tcp/3389 full", or "... default" when cleared, with
        /// "for hub-0" when it is for one hub.
        var levelChanges: [String] = []
        /// Answers SetServiceLevel; by default it is done.
        var levelReply: Reply<Groupn_Agent_V1_SetServiceLevelResponse> = {
            .with { $0.done = Groupn_Agent_V1_Done() }
        }
        /// Each adapter rule change as "prefer en0 10", "never bridge100", "auto en0".
        var adapterChanges: [String] = []
        /// Answers an adapter rule change instead of making it, such as a refusal.
        var adapterRefusal: ResponseError?
        /// While set, the adapter rule calls fail with it, such as UNIMPLEMENTED.
        var adapterFault: AgentCallError?
        /// Each change to an app's own adapters as "org.mozilla.firefox en0 en7", or
        /// "clear org.mozilla.firefox".
        var appAdapterChanges: [String] = []
        var appAdapterRefusal: ResponseError?
        var appAdapterReads = 0
        /// While set, ListAdapterExceptions fails with it, such as UNIMPLEMENTED.
        var appAdapterFault: AgentCallError?
        var nameReads = 0
        /// Answers ListPeerNames; by default as an agent from before there were names.
        var namesReply: Reply<Groupn_Agent_V1_ListPeerNamesResponse> = {
            () async throws(AgentCallError) in throw .unimplemented("no ListPeerNames")
        }
    }

    typealias Reply<Response> = @Sendable () async throws(AgentCallError) -> Response

    let state = Mutex(State())

    /// While set, every watch fails at once, as with no agent on the socket.
    var unavailable: Bool {
        get { state.withLock { $0.unavailable } }
        set { state.withLock { $0.unavailable = newValue } }
    }

    var watches: Int { state.withLock { $0.watches } }
    var connects: Int { state.withLock { $0.connects } }
    var disconnects: Int { state.withLock { $0.disconnects } }
    var previews: Int { state.withLock { $0.previews } }

    var lastImport: (profile: Profile, connect: Bool, name: String?)? {
        state.withLock { $0.lastImport }
    }

    var hubCalls: [String] { state.withLock { $0.hubCalls } }

    func push(_ status: AgentStatus) {
        state.withLock { _ = $0.stream.continuation.yield(status) }
    }

    /// Ends the current stream, with an error or as the agent closing it.
    func endStream(_ error: (any Error)? = nil) {
        state.withLock {
            $0.stream.continuation.finish(throwing: error)
            $0.stream = AsyncThrowingStream.makeStream()
        }
    }

    func watchStatus(_ onStatus: @escaping @Sendable (AgentStatus) async -> Void) async throws {
        let (stream, unavailable) = state.withLock {
            $0.watches += 1
            return ($0.stream.stream, $0.unavailable)
        }
        if unavailable {
            throw AgentCallError.unavailable("no agent")
        }
        for try await status in stream {
            await onStatus(status)
        }
    }

    func connect() async throws(AgentCallError) -> Groupn_Agent_V1_ConnectResponse {
        let reply = state.withLock {
            $0.connects += 1
            return $0.connectReply
        }
        return try reply()
    }

    func disconnect() async throws(AgentCallError) -> Groupn_Agent_V1_DisconnectResponse {
        state.withLock {
            $0.disconnects += 1
            return $0.disconnectReply
        }()
    }

    var profilesSet: [Profile] { state.withLock { $0.profilesSet } }
    var exitsSet: [Exit] { state.withLock { $0.exitsSet } }
    var peerReads: Int { state.withLock { $0.peerReads } }
    var deviceReads: Int { state.withLock { $0.deviceReads } }
    var nameReads: Int { state.withLock { $0.nameReads } }
    var serviceReads: Int { state.withLock { $0.serviceReads } }
    var addressesRequested: [UInt32] { state.withLock { $0.addressesRequested } }
    var localReads: Int { state.withLock { $0.localReads } }
    var localSaves: [[LocalService]] { state.withLock { $0.localSaves } }
    var ruleReads: Int { state.withLock { $0.ruleReads } }
    var ruleChanges: [String] { state.withLock { $0.ruleChanges } }
    var ruleImports: [(content: [UInt8], dryRun: Bool)] { state.withLock { $0.ruleImports } }
    var challenges: [AdminAction] { state.withLock { $0.challenges } }
    var runs: [(nonce: String, signature: String)] { state.withLock { $0.runs } }
    var settingsReads: Int { state.withLock { $0.settingsReads } }
    var diagnosticsClients: [String] { state.withLock { $0.diagnosticsClients } }
    var updatesReads: Int { state.withLock { $0.updatesReads } }
    var autoUpdatesSet: [Bool] { state.withLock { $0.autoUpdatesSet } }
    var lanDirectSet: [Bool] { state.withLock { $0.lanDirectSet } }
    var appAdapterChanges: [String] { state.withLock { $0.appAdapterChanges } }
    var appAdapterReads: Int { state.withLock { $0.appAdapterReads } }
    var updateChecks: Int { state.withLock { $0.updateChecks } }

    /// Changes the fake's state, such as a reply, under its lock.
    func set(_ change: (inout State) -> Void) {
        state.withLock { change(&$0) }
    }

    func setProfile(_ profile: Profile) async throws(AgentCallError)
        -> Groupn_Agent_V1_SetProfileResponse
    {
        let reply = state.withLock {
            $0.profilesSet.append(profile)
            return $0.setProfileReply
        }
        return try await reply()
    }

    func setExit(_ exit: Exit) async throws(AgentCallError) -> Groupn_Agent_V1_SetExitResponse {
        let reply = state.withLock {
            $0.exitsSet.append(exit)
            return $0.setExitReply
        }
        return try await reply()
    }

    func listPeers() async throws(AgentCallError) -> Groupn_Agent_V1_ListPeersResponse {
        let reply = state.withLock {
            $0.peerReads += 1
            return $0.peersReply
        }
        return try await reply()
    }

    func listDevices() async throws(AgentCallError) -> Groupn_Agent_V1_ListDevicesResponse {
        let reply = state.withLock {
            $0.deviceReads += 1
            return $0.devicesReply
        }
        return try await reply()
    }

    func listPeerNames() async throws(AgentCallError) -> Groupn_Agent_V1_ListPeerNamesResponse {
        let reply = state.withLock {
            $0.nameReads += 1
            return $0.namesReply
        }
        return try await reply()
    }

    func listServices() async throws(AgentCallError) -> Groupn_Agent_V1_ListServicesResponse {
        let reply = state.withLock {
            $0.serviceReads += 1
            return $0.servicesReply
        }
        return try await reply()
    }

    func listFreeAddresses() async throws(AgentCallError)
        -> Groupn_Agent_V1_ListFreeAddressesResponse
    {
        try await state.withLock { $0.freeReply }()
    }

    func requestAddress(_ host: UInt32) async throws(AgentCallError)
        -> Groupn_Agent_V1_RequestAddressResponse
    {
        let reply = state.withLock {
            $0.addressesRequested.append(host)
            return $0.addressReply
        }
        return try await reply(host)
    }

    func listLocalServices() async throws(AgentCallError)
        -> Groupn_Agent_V1_ListLocalServicesResponse
    {
        let reply = state.withLock {
            $0.localReads += 1
            return $0.localReply
        }
        return try await reply()
    }

    func setLocalServices(_ services: [LocalService]) async throws(AgentCallError)
        -> Groupn_Agent_V1_SetLocalServicesResponse
    {
        let reply = state.withLock {
            $0.localSaves.append(services)
            return $0.setLocalReply
        }
        return try await reply(services)
    }

    func listRules() async throws(AgentCallError) -> Groupn_Agent_V1_ListRulesResponse {
        let (rules, unavailable) = state.withLock {
            $0.ruleReads += 1
            return ($0.rules, $0.rulesUnavailable)
        }
        if unavailable {
            throw .unavailable("no agent")
        }
        return .with { $0.rules = rules }
    }

    func addRule(_ list: RuleList, _ value: String, _ match: DomainMatch, through: String?)
        async throws(AgentCallError) -> Groupn_Agent_V1_AddRuleResponse
    {
        state.withLock {
            $0.ruleChanges.append("add \(Self.word(list)) \(value)\(Self.via(through))")
            if let refusal = $0.ruleRefusal {
                return .with { $0.error = refusal }
            }
            var rule = value.hasPrefix("app:")
                ? SampleRules.app(String(value.dropFirst(4)))
                : SampleRules.parse(value, match)
            if let through, !through.isEmpty {
                rule.profile = through
            }
            Self.append(rule, to: list, in: &$0.rules)
            return .with { $0.rule = rule }
        }
    }

    func updateRule(
        _ rule: RoutingRule,
        _ list: RuleList,
        _ value: String,
        _ match: DomainMatch,
        through: String?
    ) async throws(AgentCallError) -> Groupn_Agent_V1_UpdateRuleResponse {
        state.withLock {
            $0.ruleChanges.append(
                "update \(RuleText.value(of: rule)) to \(Self.word(list)) \(value)"
                    + Self.via(through)
            )
            if let refusal = $0.ruleRefusal {
                return .with { $0.error = refusal }
            }
            var updated = SampleRules.parse(value, match)
            if let index = $0.rules.always.firstIndex(where: { Self.target($0) == rule }) {
                let hub = through ?? $0.rules.always[index].profile
                if list == .always, !hub.isEmpty {
                    updated.profile = hub
                }
                if list == .always {
                    $0.rules.always[index] = updated
                } else {
                    $0.rules.always.remove(at: index)
                    $0.rules.never.append(updated)
                }
            } else if let index = $0.rules.never.firstIndex(of: rule) {
                if list == .never {
                    $0.rules.never[index] = updated
                } else {
                    $0.rules.never.remove(at: index)
                    $0.rules.always.append(updated)
                }
            }
            return .with { $0.rule = updated }
        }
    }

    func removeRule(_ rule: RoutingRule) async throws(AgentCallError)
        -> Groupn_Agent_V1_RemoveRuleResponse
    {
        state.withLock {
            $0.ruleChanges.append("remove \(RuleText.value(of: rule))")
            if let refusal = $0.ruleRefusal {
                return .with { $0.error = refusal }
            }
            let isAlways = $0.rules.always.contains { Self.target($0) == rule }
            let from: RuleList = isAlways ? .always : .never
            $0.rules.always.removeAll { Self.target($0) == rule }
            $0.rules.never.removeAll { $0 == rule }
            return .with { $0.removedFrom = from }
        }
    }

    func importRules(_ content: [UInt8], dryRun: Bool) async throws(AgentCallError)
        -> Groupn_Agent_V1_ImportRulesResponse
    {
        state.withLock {
            $0.ruleImports.append((content, dryRun))
            return $0.importRulesReply
        }(content, dryRun)
    }

    func exportRules() async throws(AgentCallError) -> Groupn_Agent_V1_ExportRulesResponse {
        state.withLock { $0.exportRulesReply }
    }

    private static func word(_ list: RuleList) -> String {
        list == .never ? "never" : "always"
    }

    private static func via(_ through: String?) -> String {
        through.map { " via \($0.isEmpty ? "selected" : $0)" } ?? ""
    }

    /// The rule without its hub, as a request names it.
    private static func target(_ rule: RoutingRule) -> RoutingRule {
        var target = rule
        target.clearProfile()
        return target
    }

    private static func append(_ rule: RoutingRule, to list: RuleList, in lists: inout RuleLists) {
        if list == .never {
            lists.never.append(rule)
        } else {
            lists.always.append(rule)
        }
    }

    func previewBundle(_ bundle: [UInt8]) async throws(AgentCallError)
        -> Groupn_Agent_V1_PreviewBundleResponse
    {
        let reply = state.withLock {
            $0.previews += 1
            return $0.previewReply
        }
        return try reply()
    }

    func importBundle(_ bundle: [UInt8], startProfile: Profile, connect: Bool, name: String?)
        async throws(AgentCallError) -> Groupn_Agent_V1_ImportBundleResponse
    {
        state.withLock {
            $0.lastImport = (startProfile, connect, name)
            return $0.importReply
        }()
    }

    private func changeHub(_ call: String) async throws(AgentCallError) -> ResponseError? {
        let reply = state.withLock {
            $0.hubCalls.append(call)
            return $0.hubReply
        }
        return try await reply()
    }

    func connectProfile(_ id: String) async throws(AgentCallError)
        -> Groupn_Agent_V1_ConnectProfileResponse
    {
        let refusal = try await changeHub("connect \(id)")
        return .with { $0.result = refusal.map { .error($0) } ?? .done(Groupn_Agent_V1_Done()) }
    }

    func disconnectProfile(_ id: String) async throws(AgentCallError)
        -> Groupn_Agent_V1_DisconnectProfileResponse
    {
        let refusal = try await changeHub("disconnect \(id)")
        return .with { $0.result = refusal.map { .error($0) } ?? .done(Groupn_Agent_V1_Done()) }
    }

    func selectProfile(_ id: String) async throws(AgentCallError)
        -> Groupn_Agent_V1_SelectProfileResponse
    {
        let refusal = try await changeHub("select \(id)")
        return .with { $0.result = refusal.map { .error($0) } ?? .done(Groupn_Agent_V1_Done()) }
    }

    func renameProfile(_ id: String, name: String) async throws(AgentCallError)
        -> Groupn_Agent_V1_RenameProfileResponse
    {
        let refusal = try await changeHub("rename \(id) \(name)")
        return .with { $0.result = refusal.map { .error($0) } ?? .name(name) }
    }

    func removeProfile(_ id: String) async throws(AgentCallError)
        -> Groupn_Agent_V1_RemoveProfileResponse
    {
        let refusal = try await changeHub("remove \(id)")
        return .with { $0.result = refusal.map { .error($0) } ?? .done(Groupn_Agent_V1_Done()) }
    }

    func createAdminChallenge(_ action: AdminAction) async throws(AgentCallError)
        -> Groupn_Agent_V1_CreateAdminChallengeResponse
    {
        state.withLock {
            $0.challenges.append(action)
            let reply = $0.challengeReply(action, $0.challenges.count)
            if case .challenge(let challenge)? = reply.result {
                $0.openChallenges[challenge.nonce] = action
            }
            return reply
        }
    }

    func runAdminAction(nonce: String, signature: String) async throws(AgentCallError)
        -> Groupn_Agent_V1_RunAdminActionResponse
    {
        await state.withLock { $0.beforeRun }()
        return state.withLock {
            $0.runs.append((nonce, signature))
            guard let action = $0.openChallenges.removeValue(forKey: nonce) else {
                return .with {
                    $0.error = Admins.refused(.with {
                        $0.challengeUnknown = Groupn_Agent_V1_ApiError.ChallengeUnknown()
                    })
                }
            }
            return $0.runReply(action)
        }
    }

    func getAuditLog(limit: UInt32) async throws(AgentCallError)
        -> Groupn_Agent_V1_GetAuditLogResponse
    {
        state.withLock { $0.auditReply }()
    }

    func getServerSettings() async throws(AgentCallError)
        -> Groupn_Agent_V1_GetServerSettingsResponse
    {
        state.withLock {
            $0.settingsReads += 1
            return $0.settingsReply
        }()
    }

    func exportDiagnostics(client: String) async throws(AgentCallError)
        -> Groupn_Agent_V1_ExportDiagnosticsResponse
    {
        let reply = state.withLock {
            $0.diagnosticsClients.append(client)
            return $0.diagnosticsReply
        }
        return try await reply()
    }

    func getAgentInfo() async throws(AgentCallError) -> Groupn_Agent_V1_GetAgentInfoResponse {
        let info = state.withLock { $0.agentInfo }
        return .with { $0.info = info }
    }

    func getUpdates() async throws(AgentCallError) -> Groupn_Agent_V1_GetUpdatesResponse {
        let (updates, fault) = state.withLock {
            $0.updatesReads += 1
            if let pending = $0.pendingCheck {
                if pending.lag == 0 {
                    $0.updates = pending.updates
                    $0.pendingCheck = nil
                } else {
                    $0.pendingCheck = (pending.lag - 1, pending.updates)
                }
            }
            return ($0.updates, $0.updatesFault)
        }
        if let fault {
            throw fault
        }
        return .with { $0.updates = updates }
    }

    func setAutoUpdate(_ enabled: Bool) async throws(AgentCallError)
        -> Groupn_Agent_V1_SetAutoUpdateResponse
    {
        let fault = state.withLock {
            $0.autoUpdatesSet.append(enabled)
            if $0.updatesFault == nil {
                $0.updates.enabled = enabled
            }
            return $0.updatesFault
        }
        if let fault {
            throw fault
        }
        return .with { $0.done = Groupn_Agent_V1_Done() }
    }

    func setLanDirect(_ enabled: Bool) async throws(AgentCallError)
        -> Groupn_Agent_V1_SetLanDirectResponse
    {
        let reply = state.withLock {
            $0.lanDirectSet.append(enabled)
            return $0.lanDirectReply
        }
        return try await reply()
    }

    func checkForUpdates() async throws(AgentCallError) -> Groupn_Agent_V1_CheckForUpdatesResponse {
        let fault = state.withLock {
            $0.updateChecks += 1
            $0.pendingCheck = $0.checkFinds
            return $0.updatesFault
        }
        if let fault {
            throw fault
        }
        return .with { $0.done = Groupn_Agent_V1_Done() }
    }

    var levelChanges: [String] { state.withLock { $0.levelChanges } }
    var adapterChanges: [String] { state.withLock { $0.adapterChanges } }

    func setServiceLevel(
        peer: String,
        transport: Transport,
        port: UInt32,
        level: AccessLevel?,
        profile: String?
    ) async throws(AgentCallError) -> Groupn_Agent_V1_SetServiceLevelResponse {
        let reply = state.withLock {
            let word = level.map { "\($0)" } ?? "default"
            let protocolName = transport == .udp ? "udp" : "tcp"
            let hub = profile.map { " for \($0)" } ?? ""
            $0.levelChanges.append("\(peer) \(protocolName)/\(port) \(word)\(hub)")
            return $0.levelReply
        }
        return try await reply()
    }

    func listAdapterRules() async throws(AgentCallError)
        -> Groupn_Agent_V1_ListAdapterRulesResponse
    {
        .with { $0.rules = Groupn_Agent_V1_AdapterRules() }
    }

    func setAdapterRule(id: String, rule: AdapterRule) async throws(AgentCallError)
        -> Groupn_Agent_V1_SetAdapterRuleResponse
    {
        let (refusal, fault) = state.withLock {
            let change = rule.kind == .never ? "never \(id)" : "prefer \(id) \(rule.priority)"
            $0.adapterChanges.append(change)
            return ($0.adapterRefusal, $0.adapterFault)
        }
        if let fault {
            throw fault
        }
        if let refusal {
            return .with { $0.error = refusal }
        }
        return .with {
            $0.entry.id = id
            $0.entry.rule = rule
        }
    }

    func clearAdapterRule(id: String) async throws(AgentCallError)
        -> Groupn_Agent_V1_ClearAdapterRuleResponse
    {
        let (refusal, fault) = state.withLock {
            $0.adapterChanges.append("auto \(id)")
            return ($0.adapterRefusal, $0.adapterFault)
        }
        if let fault {
            throw fault
        }
        if let refusal {
            return .with { $0.error = refusal }
        }
        return .with { $0.cleared = true }
    }

    func listAppAdapters() async throws(AgentCallError)
        -> Groupn_Agent_V1_ListAdapterExceptionsResponse
    {
        let fault = state.withLock {
            $0.appAdapterReads += 1
            return $0.appAdapterFault
        }
        if let fault {
            throw fault
        }
        return .with { $0.exceptions = Groupn_Agent_V1_AdapterExceptions() }
    }

    func setAppAdapters(_ wanted: AppAdapters) async throws(AgentCallError)
        -> Groupn_Agent_V1_SetAdapterExceptionResponse
    {
        let refusal = state.withLock {
            $0.appAdapterChanges.append(([wanted.app] + wanted.adapters).joined(separator: " "))
            return $0.appAdapterRefusal
        }
        return refusal.map { refusal in .with { $0.error = refusal } }
            ?? .with { $0.exception = wanted }
    }

    func clearAppAdapters(app: String) async throws(AgentCallError)
        -> Groupn_Agent_V1_ClearAdapterExceptionResponse
    {
        let refusal = state.withLock {
            $0.appAdapterChanges.append("clear \(app)")
            return $0.appAdapterRefusal
        }
        return refusal.map { refusal in .with { $0.error = refusal } }
            ?? .with { $0.cleared = true }
    }
}

/// A file picker that hands over what the test set; nil is a cancelled pick.
@MainActor
final class FakePicker: FilePicker {
    var picked: PickedFile?

    func pick() async -> PickedFile? {
        picked
    }
}

/// A save panel that answers what the test set, and keeps each file it was given.
@MainActor
final class FakeSaver: FileSaver {
    var result = SaveResult.saved
    private(set) var saves: [ExportedFile] = []
    private(set) var folderSaves: [[ExportedFile]] = []

    func save(_ file: ExportedFile) async -> SaveResult {
        saves.append(file)
        return result
    }

    func saveIntoFolder(_ files: [ExportedFile]) async -> SaveResult {
        folderSaves.append(files)
        return result
    }
}

/// The design's five rules (design/screens/ScreenRules.dc.html).
enum SampleRules {
    static func lists() -> RuleLists {
        .with {
            $0.always = [
                parse("example.com"),
                parse("intranet.example.org", .exact),
                parse("203.0.113.0/24"),
            ]
            $0.never = [parse("media.example.com"), parse("198.51.100.7")]
        }
    }

    /// A rule as the agent would store it; the test's value must be valid.
    static func parse(_ value: String, _ match: DomainMatch = .withSubdomains) -> RoutingRule {
        guard let rule = RuleText.parse(value, match).rule else {
            preconditionFailure("not a rule: \(value)")
        }
        return rule
    }

    /// An application rule as the agent stores it.
    static func app(_ id: String) -> RoutingRule {
        .with { $0.app = AppRule.with { $0.id = id } }
    }
}

@MainActor
final class FakeClipboard: Clipboard {
    var text: String?

    func setText(_ text: String) {
        self.text = text
    }
}

/// A delay that ends only when the test releases it, or its task is cancelled.
final class ManualDelay: Sendable {
    private struct Waits {
        var next = 0
        var pending: [Int: CheckedContinuation<Void, any Error>] = [:]
        var cancelled: Set<Int> = []
    }

    private let waits = Mutex(Waits())

    var pending: Int {
        waits.withLock { $0.pending.count }
    }

    var delay: Delay {
        { [self] _ in try await wait() }
    }

    func releaseAll() {
        let all = waits.withLock {
            let all = $0.pending
            $0.pending = [:]
            return all
        }
        for continuation in all.values {
            continuation.resume()
        }
    }

    private func wait() async throws {
        let id = waits.withLock {
            $0.next += 1
            return $0.next
        }
        try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { continuation in
                let cancelled = waits.withLock {
                    if $0.cancelled.contains(id) {
                        return true
                    }
                    $0.pending[id] = continuation
                    return false
                }
                if cancelled {
                    continuation.resume(throwing: CancellationError())
                }
            }
        } onCancel: {
            let continuation = waits.withLock {
                $0.cancelled.insert(id)
                return $0.pending.removeValue(forKey: id)
            }
            continuation?.resume(throwing: CancellationError())
        }
    }
}

/// A clock stopped at 2026-11-28 09:30 UTC, formatting in UTC with British English.
enum FixedTime {
    static let now = utc(2026, 11, 28, 9, 30)

    static let clock = StatusClock(
        now: { now },
        timeZone: TimeZone(identifier: "UTC")!,
        locale: Locale(identifier: "en_GB")
    )

    /// 09:14 as this system's formatter writes it ("09:14" or "9:14" depending on its data).
    static let at0914 = clock.describe(utc(2026, 11, 28, 9, 14))

    static func utc(_ year: Int, _ month: Int, _ day: Int, _ hour: Int, _ minute: Int) -> Date {
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = TimeZone(identifier: "UTC")!
        return calendar.date(
            from: DateComponents(year: year, month: month, day: day, hour: hour, minute: minute)
        )!
    }
}

/// Statuses as the agent sends them, with the design's sample values.
enum Statuses {
    static let at0914 = Google_Protobuf_Timestamp(date: FixedTime.utc(2026, 11, 28, 9, 14))

    static var full: Groupn_Agent_V1_Selection {
        .with {
            $0.profile = .full
            $0.exit = .reality
        }
    }

    static func firstRun() -> AgentStatus {
        .with {
            $0.connection.off = Groupn_Agent_V1_ConnectionState.Off()
            $0.routes = Groupn_Agent_V1_Routes()
            $0.rules = Groupn_Agent_V1_RuleCounts()
        }
    }

    static func off(always: UInt32 = 0, never: UInt32 = 0) -> AgentStatus {
        var routes = Groupn_Agent_V1_Routes()
        routes.internet = .direct
        if always > 0 {
            routes.always = .through
        }
        var connection = Groupn_Agent_V1_ConnectionState()
        connection.off = Groupn_Agent_V1_ConnectionState.Off()
        return withProfile(connection, routes, always, never)
    }

    static func connecting() -> AgentStatus {
        var routes = Groupn_Agent_V1_Routes()
        routes.lan = .waiting
        routes.internet = .waiting
        var connection = Groupn_Agent_V1_ConnectionState()
        connection.connecting.selection = full
        return withProfile(connection, routes, 0, 0)
    }

    static func connected(
        always: UInt32 = 3,
        never: UInt32 = 2,
        since: Google_Protobuf_Timestamp = at0914
    ) -> AgentStatus {
        var routes = Groupn_Agent_V1_Routes()
        routes.lan = .through
        routes.internet = .through
        if always > 0 {
            routes.always = .through
        }
        if never > 0 {
            routes.never = .direct
        }
        var connection = Groupn_Agent_V1_ConnectionState()
        connection.connected.selection = full
        connection.connected.since = since
        return withProfile(connection, routes, always, never)
    }

    static func down(always: UInt32 = 3, never: UInt32 = 2) -> AgentStatus {
        var routes = Groupn_Agent_V1_Routes()
        routes.lan = .unreachable
        routes.internet = .waiting
        if always > 0 {
            routes.always = .bypassed
        }
        if never > 0 {
            routes.never = .direct
        }
        var connection = Groupn_Agent_V1_ConnectionState()
        connection.down.selection = full
        connection.down.since = at0914
        return withProfile(connection, routes, always, never)
    }

    static func reconnecting() -> AgentStatus {
        var routes = Groupn_Agent_V1_Routes()
        routes.lan = .waiting
        routes.internet = .waiting
        var connection = Groupn_Agent_V1_ConnectionState()
        connection.reconnecting.selection = full
        connection.reconnecting.since = at0914
        return withProfile(connection, routes, 0, 0)
    }

    /// The status with the CDN exit route offered as well as REALITY.
    static func withCdn(_ status: AgentStatus) -> AgentStatus {
        var status = status
        status.exits.append(.cdn)
        return status
    }

    /// The status with another profile and exit route, wherever it names them.
    static func selecting(_ status: AgentStatus, _ profile: Profile, _ exit: Exit) -> AgentStatus {
        var status = status
        let selection = Groupn_Agent_V1_Selection.with {
            $0.profile = profile
            $0.exit = exit
        }
        status.selection = selection
        switch status.connection.state {
        case .connecting: status.connection.connecting.selection = selection
        case .connected: status.connection.connected.selection = selection
        case .reconnecting: status.connection.reconnecting.selection = selection
        case .down: status.connection.down.selection = selection
        case .off, nil: break
        }
        return status
    }

    private static func withProfile(
        _ connection: Groupn_Agent_V1_ConnectionState,
        _ routes: Groupn_Agent_V1_Routes,
        _ always: UInt32,
        _ never: UInt32
    ) -> AgentStatus {
        .with {
            $0.connection = connection
            $0.selection = full
            $0.exits = [.reality]
            $0.routes = routes
            $0.rules.always = always
            $0.rules.never = never
            $0.address = "10.66.0.21"
        }
    }
}

/// Three hubs: home selected and up, office up, lab off on home's network.
enum SampleHubs {
    static func three() -> [HubStatus] {
        var lab = hub(2, "lab", off)
        lab.overlay = "10.66.0.0/24"
        return [hub(0, "home", up), hub(1, "office", up), lab]
    }

    static let off = Groupn_Agent_V1_ConnectionState.with {
        $0.off = Groupn_Agent_V1_ConnectionState.Off()
    }
    static let up = Statuses.connected().connection
    static let down = Statuses.down().connection
    static let connecting = Statuses.connecting().connection

    /// The hub in `slot`: slot 0 has the id "hub-0" and is on 10.66.0.0/24.
    static func hub(
        _ slot: UInt32,
        _ name: String,
        _ connection: Groupn_Agent_V1_ConnectionState
    ) -> HubStatus {
        .with {
            $0.id = "hub-\(slot)"
            $0.name = name
            $0.overlay = "10.\(66 + slot).0.0/24"
            $0.address = "10.\(66 + slot).0.21"
            $0.slot = slot
            $0.selected = slot == 0
            $0.connection = connection
            switch connection.state {
            case .connected: $0.exitUp = true
            case .down: $0.exitUp = false
            default: break
            }
        }
    }

    /// `status` on a device with `hubs`, as many as it can hold being `max`.
    static func status(
        _ hubs: [HubStatus],
        on status: AgentStatus = Statuses.connected(),
        max: UInt32 = 8
    ) -> AgentStatus {
        var status = status
        status.profiles = hubs
        status.maxProfiles = max
        return status
    }

    /// The three hubs with the one in `slot` selected, and its address as this device's.
    static func selecting(_ slot: Int) -> AgentStatus {
        var hubs = three()
        for index in hubs.indices {
            hubs[index].selected = index == slot
        }
        var status = status(hubs)
        status.address = hubs[slot].address
        return status
    }

    /// Always rules, each through the hub in its slot.
    static func rules(_ rules: [(value: String, slot: Int?)]) -> RuleLists {
        .with {
            $0.always = rules.map { entry in
                var rule = SampleRules.parse(entry.value)
                if let slot = entry.slot {
                    rule.profile = "hub-\(slot)"
                }
                return rule
            }
        }
    }
}

enum Bundles {
    /// A node's bundle of the hub in `slot`, by its default name.
    static func ofHub(_ slot: Int, _ name: String) -> Groupn_Agent_V1_BundleSummary {
        var summary = node()
        summary.hub.id = "hub-\(slot)"
        summary.hub.name = name
        return summary
    }

    static func node() -> Groupn_Agent_V1_BundleSummary {
        .with {
            $0.peer.name = "laptop-07"
            $0.peer.kind = .node
            $0.peer.host.number = 21
            $0.peer.host.address = "10.66.0.21"
            $0.exits = [.reality]
        }
    }

    static func agentError(_ kind: Groupn_Agent_V1_AgentError.OneOf_Kind) -> ResponseError {
        .with { $0.agent.kind = kind }
    }
}

/// The design's LAN: this device (laptop-07), four nodes and two phones.
enum SampleLan {
    static func at(_ hour: Int, _ minute: Int, _ second: Int = 0) -> Google_Protobuf_Timestamp {
        Google_Protobuf_Timestamp(
            date: FixedTime.utc(2026, 11, 28, hour, minute).addingTimeInterval(Double(second))
        )
    }

    static func online(_ handshake: Google_Protobuf_Timestamp) -> Presence {
        .with { $0.online.lastHandshake = handshake }
    }

    static func offline(_ lastSeen: Google_Protobuf_Timestamp?) -> Presence {
        .with {
            $0.offline = Groupn_Agent_V1_Presence.Offline()
            if let lastSeen {
                $0.offline.lastSeen = lastSeen
            }
        }
    }

    static func peer(
        _ name: String,
        _ kind: DeviceKind,
        _ host: UInt32,
        _ presence: Presence,
        subnets: [String] = []
    ) -> PeerStatus {
        .with {
            $0.peer.name = name
            $0.peer.kind = kind
            $0.peer.host.number = host
            $0.peer.host.address = "10.66.0.\(host)"
            $0.peer.subnets = subnets
            $0.presence = presence
        }
    }

    static func peers() -> Groupn_Agent_V1_PeerList {
        .with {
            $0.peers = [
                peer("laptop-07", .node, 21, online(at(9, 29, 55))),
                peer("phone-03", .app, 25, offline(at(7, 30))),
                peer("desk-01", .node, 22, online(at(9, 29, 48))),
                peer("laptop-02", .node, 23, online(at(9, 28, 50))),
                peer("nas-04", .node, 24, online(at(9, 29, 12)), subnets: ["192.168.50.0/24"]),
                groupnPhone(peer("phone-05", .app, 26, online(at(9, 29, 30)))),
            ]
        }
    }

    /// `phone` with GrouPN's app instead of sing-box.
    static func groupnPhone(_ phone: PeerStatus) -> PeerStatus {
        var phone = phone
        phone.peer.groupnApp = true
        return phone
    }

    static func reachable() -> Reachability {
        .with { $0.reachable.checkedAt = at(9, 29) }
    }

    static func unreachable() -> Reachability {
        .with { $0.unreachable.checkedAt = at(9, 2) }
    }

    static func checking() -> Reachability {
        .with { $0.checking = Groupn_Agent_V1_Reachability.Checking() }
    }

    static func notChecked() -> Reachability {
        .with { $0.notChecked = Groupn_Agent_V1_Reachability.NotChecked() }
    }

    static func service(
        _ peer: String,
        _ name: String,
        _ transport: Transport,
        _ port: UInt32,
        _ reachability: Reachability
    ) -> ServiceEntry {
        .with {
            $0.peer = peer
            $0.service.name = name
            $0.service.transport = transport
            $0.service.port = port
            $0.reachability = reachability
        }
    }

    static func services() -> Groupn_Agent_V1_ServiceList {
        .with {
            $0.services = [
                service("nas-04", "File share", .tcp, 445, reachable()),
                service("nas-04", "Photos web app", .tcp, 8080, unreachable()),
                service("nas-04", "Media server", .tcp, 8096, checking()),
                service("desk-01", "Remote desktop", .tcp, 3389, reachable()),
                service("desk-01", "SSH", .tcp, 22, reachable()),
                service("laptop-07", "Game server", .udp, 27015, notChecked()),
            ]
        }
    }
}

/// This device's address moves and its own services.
enum Device {
    static func host(_ host: UInt32) -> Groupn_Agent_V1_OverlayHost {
        .with {
            $0.number = host
            $0.address = "10.66.0.\(host)"
        }
    }

    static func free(_ hosts: UInt32...) -> Groupn_Agent_V1_FreeAddresses {
        .with { $0.hosts = hosts.map(host) }
    }

    static func lease(_ host: UInt32) -> Groupn_Agent_V1_AddressLease {
        .with {
            $0.peer = "laptop-07"
            $0.host = self.host(host)
            $0.since = SampleLan.at(9, 30)
        }
    }

    static func taken(_ host: UInt32, by peer: String) -> ResponseError {
        .with {
            $0.server.addressTaken.host = self.host(host)
            $0.server.addressTaken.by = peer
        }
    }

    static func service(_ name: String, _ transport: Transport, _ port: UInt32, on: Bool)
        -> LocalService
    {
        .with {
            $0.service.name = name
            $0.service.transport = transport
            $0.service.port = port
            $0.announced = on
        }
    }

    /// The design's two: Game server announced, Printer settings page not.
    static func sample() -> Groupn_Agent_V1_LocalServiceList {
        .with {
            $0.services = [
                service("Game server", .udp, 27015, on: true),
                service("Printer settings page", .tcp, 631, on: false),
            ]
        }
    }
}

@MainActor
final class FakeLauncher: Launcher {
    var opened: [URL] = []
    var succeeds = true

    func open(_ url: URL) -> Bool {
        opened.append(url)
        return succeeds
    }
}

/// An answer the test hands over later, so a call stays in flight until then.
final class Gate<Value: Sendable>: Sendable {
    private struct Waits {
        var value: Value?
        var waiters: [CheckedContinuation<Value, Never>] = []
    }

    private let waits = Mutex(Waits())

    func wait() async -> Value {
        await withCheckedContinuation { continuation in
            let value = waits.withLock {
                if $0.value == nil {
                    $0.waiters.append(continuation)
                }
                return $0.value
            }
            if let value {
                continuation.resume(returning: value)
            }
        }
    }

    func open(_ value: Value) {
        let waiters = waits.withLock {
            $0.value = value
            let waiters = $0.waiters
            $0.waiters = []
            return waiters
        }
        for waiter in waiters {
            waiter.resume(returning: value)
        }
    }
}

/// Waits until a condition holds, failing the test after two seconds.
@MainActor
func waitUntil(
    _ condition: () -> Bool,
    sourceLocation: SourceLocation = #_sourceLocation
) async {
    let deadline = ContinuousClock.now + .seconds(2)
    while !condition() {
        if ContinuousClock.now > deadline {
            Issue.record("the condition did not hold within two seconds", sourceLocation: sourceLocation)
            return
        }
        try? await Task.sleep(for: .milliseconds(10))
    }
}
