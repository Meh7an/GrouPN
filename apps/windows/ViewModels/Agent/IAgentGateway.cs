using GrouPN.Agent.V1;

namespace GrouPN.ViewModels.Agent;

/// <summary>
/// The calls the shell makes to the local agent. Each returns the contract's response as it is;
/// a fault below the contract throws an <see cref="AgentException"/>.
/// </summary>
public interface IAgentGateway
{
    /// <summary>
    /// Streams the status: the current one first, then every change, until the caller cancels.
    /// The sequence ends when the agent ends the stream.
    /// </summary>
    IAsyncEnumerable<AgentStatus> WatchStatusAsync(CancellationToken cancellationToken);

    /// <summary>Starts connecting with the saved selection.</summary>
    Task<ConnectResponse> ConnectAsync(CancellationToken cancellationToken);

    /// <summary>Disconnects, or cancels a connect in progress.</summary>
    Task<DisconnectResponse> DisconnectAsync(CancellationToken cancellationToken);

    /// <summary>
    /// Changes the profile: while up or down the tunnel restarts with it; while off it is the
    /// profile the next connect uses.
    /// </summary>
    Task<SetProfileResponse> SetProfileAsync(Profile profile, CancellationToken cancellationToken);

    /// <summary>Changes the exit route, the same way as <see cref="SetProfileAsync"/>.</summary>
    Task<SetExitResponse> SetExitAsync(Exit exit, CancellationToken cancellationToken);

    /// <summary>Lists every peer with its presence, read from the server now.</summary>
    Task<ListPeersResponse> ListPeersAsync(CancellationToken cancellationToken);

    /// <summary>
    /// Lists the peers of every connected hub, one entry per device (revision 27). It waits a few
    /// seconds at most for a slow hub.
    /// </summary>
    Task<ListDevicesResponse> ListDevicesAsync(CancellationToken cancellationToken);

    /// <summary>
    /// Lists the names this device and every hub's peers are reached by (revision 29). It asks no
    /// hub.
    /// </summary>
    Task<ListPeerNamesResponse> ListPeerNamesAsync(CancellationToken cancellationToken);

    /// <summary>Lists every announced service with the server's last reachability check.</summary>
    Task<ListServicesResponse> ListServicesAsync(CancellationToken cancellationToken);

    /// <summary>Lists the host numbers still free in the server's pool.</summary>
    Task<ListFreeAddressesResponse> ListFreeAddressesAsync(CancellationToken cancellationToken);

    /// <summary>
    /// Moves this device to another host number. The agent answers once the tunnel is back on
    /// the new address and the server answers there, or the confirmation gave up.
    /// </summary>
    Task<RequestAddressResponse> RequestAddressAsync(
        uint host,
        CancellationToken cancellationToken);

    /// <summary>Lists the services on this device, announced or not.</summary>
    Task<ListLocalServicesResponse> ListLocalServicesAsync(CancellationToken cancellationToken);

    /// <summary>
    /// Replaces the services on this device. The agent saves them in any state and announces the
    /// announced ones once it reaches the server.
    /// </summary>
    Task<SetLocalServicesResponse> SetLocalServicesAsync(
        IEnumerable<LocalService> services,
        CancellationToken cancellationToken);

    /// <summary>
    /// Sets this device's own access level for a peer's service; a null level clears it, so the
    /// level the peer announces applies again. <paramref name="profile"/> is the hub the level
    /// counts for, by id; null sets the one for every hub. Each is set and cleared on its own.
    /// </summary>
    Task<SetServiceLevelResponse> SetServiceLevelAsync(
        string peer,
        Transport transport,
        uint port,
        AccessLevel? level,
        string? profile,
        CancellationToken cancellationToken);

    /// <summary>Sets one adapter's rule: preferred with a priority, or never.</summary>
    Task<SetAdapterRuleResponse> SetAdapterRuleAsync(
        string id,
        AdapterRule rule,
        CancellationToken cancellationToken);

    /// <summary>Takes one adapter's rule away, which leaves it automatic.</summary>
    Task<ClearAdapterRuleResponse> ClearAdapterRuleAsync(
        string id,
        CancellationToken cancellationToken);

    /// <summary>
    /// Every app's own adapters; an agent before contract revision 28 does not have the call.
    /// </summary>
    Task<ListAdapterExceptionsResponse> ListAppAdaptersAsync(CancellationToken cancellationToken);

    /// <summary>Gives an app its own adapters, replacing the ones it has.</summary>
    Task<SetAdapterExceptionResponse> SetAppAdaptersAsync(
        AdapterException wanted,
        CancellationToken cancellationToken);

    /// <summary>Has an app follow the device's order again.</summary>
    Task<ClearAdapterExceptionResponse> ClearAppAdaptersAsync(
        string app,
        CancellationToken cancellationToken);

    /// <summary>Returns both rule lists, each in the order its rules were added.</summary>
    Task<ListRulesResponse> ListRulesAsync(CancellationToken cancellationToken);

    /// <summary>
    /// Adds an address, a range, a domain or ports to the end of a list; the agent checks the
    /// value. <paramref name="profile"/> is the hub an always rule goes through, by id; null is
    /// the selected one.
    /// </summary>
    Task<AddRuleResponse> AddRuleAsync(
        RuleList list,
        string value,
        DomainMatch match,
        string? profile,
        CancellationToken cancellationToken);

    /// <summary>
    /// Replaces <paramref name="rule"/> in one step: in place in the same list, or at the end of
    /// the other one. A null <paramref name="profile"/> keeps the rule's hub; an empty one
    /// makes it the selected hub.
    /// </summary>
    Task<UpdateRuleResponse> UpdateRuleAsync(
        RoutingRule rule,
        RuleList list,
        string value,
        DomainMatch match,
        string? profile,
        CancellationToken cancellationToken);

    /// <summary>Removes a rule from whichever list holds it.</summary>
    Task<RemoveRuleResponse> RemoveRuleAsync(
        RoutingRule rule,
        CancellationToken cancellationToken);

    /// <summary>
    /// Adds a rules file's rules to their lists; with <paramref name="dryRun"/> it changes
    /// nothing and answers what it would do.
    /// </summary>
    Task<ImportRulesResponse> ImportRulesAsync(
        ReadOnlyMemory<byte> content,
        bool dryRun,
        CancellationToken cancellationToken);

    /// <summary>Returns both lists as a rules file.</summary>
    Task<ExportRulesResponse> ExportRulesAsync(CancellationToken cancellationToken);

    /// <summary>Describes a bundle file without importing it.</summary>
    Task<PreviewBundleResponse> PreviewBundleAsync(
        ReadOnlyMemory<byte> bundle,
        CancellationToken cancellationToken);

    /// <summary>
    /// Imports a bundle file: as the device's first hub, as another one, or in place of the keys
    /// and address of the hub it is for. <paramref name="name"/> names the hub; null lets the
    /// agent keep or make a name.
    /// </summary>
    Task<ImportBundleResponse> ImportBundleAsync(
        ReadOnlyMemory<byte> bundle,
        Profile startProfile,
        bool connect,
        string? name,
        CancellationToken cancellationToken);

    /// <summary>Connects one hub beside the others, by id.</summary>
    Task<ConnectProfileResponse> ConnectProfileAsync(
        string profile,
        CancellationToken cancellationToken);

    /// <summary>Disconnects one hub, or cancels its connect in progress.</summary>
    Task<DisconnectProfileResponse> DisconnectProfileAsync(
        string profile,
        CancellationToken cancellationToken);

    /// <summary>
    /// Makes one hub the selected one: its profile, exit route, peers and services are the ones
    /// the device uses. No hub's tunnel restarts for it.
    /// </summary>
    Task<SelectProfileResponse> SelectProfileAsync(
        string profile,
        CancellationToken cancellationToken);

    /// <summary>
    /// Renames a hub on this device; the agent answers the name it kept, with a number where
    /// another hub has it already.
    /// </summary>
    Task<RenameProfileResponse> RenameProfileAsync(
        string profile,
        string name,
        CancellationToken cancellationToken);

    /// <summary>Disconnects a hub that is not selected and deletes its keys.</summary>
    Task<RemoveProfileResponse> RemoveProfileAsync(
        string profile,
        CancellationToken cancellationToken);

    /// <summary>Asks the server for a single-use challenge bound to one admin action.</summary>
    Task<CreateAdminChallengeResponse> CreateAdminChallengeAsync(
        AdminAction action,
        CancellationToken cancellationToken);

    /// <summary>
    /// Sends the armored SSH signature over a challenge's message; the server then runs the
    /// challenge's action.
    /// </summary>
    Task<RunAdminActionResponse> RunAdminActionAsync(
        string nonce,
        string signature,
        CancellationToken cancellationToken);

    /// <summary>
    /// Reads the audit log, newest first. The server answers only within 15 minutes of this
    /// device's own Unlock.
    /// </summary>
    Task<GetAuditLogResponse> GetAuditLogAsync(uint limit, CancellationToken cancellationToken);

    /// <summary>
    /// Reads the server's REALITY SNI and CDN fallback. The server answers only within 15
    /// minutes of this device's own Unlock.
    /// </summary>
    Task<GetServerSettingsResponse> GetServerSettingsAsync(CancellationToken cancellationToken);

    /// <summary>
    /// Asks for a redacted diagnostics report; <paramref name="client"/> names this app and its
    /// version in the report's header.
    /// </summary>
    Task<ExportDiagnosticsResponse> ExportDiagnosticsAsync(
        string client,
        CancellationToken cancellationToken);

    /// <summary>Returns the agent's version and the contract revision it serves.</summary>
    Task<GetAgentInfoResponse> GetAgentInfoAsync(CancellationToken cancellationToken);

    /// <summary>
    /// Reads the automatic updates: on or off, the agent's version, the newest release seen, and
    /// how the last check and the last install ended.
    /// </summary>
    Task<GetUpdatesResponse> GetUpdatesAsync(CancellationToken cancellationToken);

    /// <summary>Turns automatic updates on or off for this device.</summary>
    Task<SetAutoUpdateResponse> SetAutoUpdateAsync(
        bool enabled,
        CancellationToken cancellationToken);

    /// <summary>
    /// Lets this device and others on its LAN reach each other without the hub, or not.
    /// </summary>
    Task<SetLanDirectResponse> SetLanDirectAsync(
        bool enabled,
        CancellationToken cancellationToken);

    /// <summary>
    /// Asks for a check now. The agent answers at once; <see cref="GetUpdatesAsync"/> shows how
    /// it went.
    /// </summary>
    Task<CheckForUpdatesResponse> CheckForUpdatesAsync(CancellationToken cancellationToken);
}

/// <summary>A call that failed below the contract.</summary>
public class AgentException(string message, Exception? inner) : Exception(message, inner);

/// <summary>The agent does not answer: it is stopped, still starting, or went away.</summary>
public sealed class AgentUnavailableException(string message, Exception? inner)
    : AgentException(message, inner);

/// <summary>The agent answered with a fault, such as a call it does not have.</summary>
public class AgentFaultException(string message, Exception? inner)
    : AgentException(message, inner);

/// <summary>
/// The agent does not have the call: it serves a contract revision older than the one that
/// added it.
/// </summary>
public sealed class AgentOutdatedException(string message, Exception? inner)
    : AgentFaultException(message, inner);
