using System.Runtime.CompilerServices;
using System.Threading.Channels;
using Google.Protobuf.WellKnownTypes;
using GrouPN.Agent.V1;
using GrouPN.ViewModels.Admin;
using GrouPN.ViewModels.Agent;
using RuleText = GrouPN.ViewModels.Rules.RuleText;

namespace GrouPN.ViewModels.Tests;

/// <summary>An agent in memory: tests push statuses and set each call's answer.</summary>
internal sealed class FakeGateway : IAgentGateway
{
    private Channel<AgentStatus> _stream = Channel.CreateUnbounded<AgentStatus>();

    /// <summary>While set, every watch fails at once, as with no agent on the pipe.</summary>
    public bool Unavailable { get; set; }

    public int Watches { get; private set; }

    public int Connects { get; private set; }

    public int Disconnects { get; private set; }

    public Func<ConnectResponse> ConnectReply { get; set; } =
        () => new ConnectResponse { Done = new Done() };

    public Func<DisconnectResponse> DisconnectReply { get; set; } =
        () => new DisconnectResponse { Done = new Done() };

    /// <summary>Answers SetProfile; a task the test holds keeps the switch in flight.</summary>
    public Func<Task<SetProfileResponse>> SetProfileReply { get; set; } =
        () => Task.FromResult(new SetProfileResponse { Done = new Done() });

    public Func<Task<SetExitResponse>> SetExitReply { get; set; } =
        () => Task.FromResult(new SetExitResponse { Done = new Done() });

    public List<Profile> ProfilesSet { get; } = [];

    public List<Exit> ExitsSet { get; } = [];

    public Func<byte[], PreviewBundleResponse> PreviewReply { get; set; } =
        _ => new PreviewBundleResponse { Summary = Bundles.Node() };

    public Func<ImportBundleResponse> ImportReply { get; set; } =
        () => new ImportBundleResponse { Summary = Bundles.Node() };

    public int Previews { get; private set; }

    public (Profile Profile, bool Connect)? LastImport { get; private set; }

    /// <summary>The hub's name each import sent; null where it sent none.</summary>
    public List<string?> ImportNames { get; } = [];

    /// <summary>Each hub change by id: "connect o", "select h", "rename o to shop".</summary>
    public List<string> HubChanges { get; } = [];

    /// <summary>Answers a hub change; a task the test holds keeps the change in flight.</summary>
    public Func<Task<Error?>> HubReply { get; set; } = () => Task.FromResult<Error?>(null);

    /// <summary>Answers ListPeers; a task the test holds keeps the read in flight.</summary>
    public Func<Task<ListPeersResponse>> PeersReply { get; set; } =
        () => Task.FromResult(new ListPeersResponse { Peers = SampleLan.Peers() });

    /// <summary>Answers ListDevices; by default as an agent older than the call.</summary>
    public Func<Task<ListDevicesResponse>> DevicesReply { get; set; } =
        () => Task.FromException<ListDevicesResponse>(new AgentOutdatedException("", null));

    public int DeviceReads { get; private set; }

    /// <summary>Answers ListPeerNames; by default as an agent older than the call.</summary>
    public Func<Task<ListPeerNamesResponse>> NamesReply { get; set; } =
        () => Task.FromException<ListPeerNamesResponse>(new AgentOutdatedException("", null));

    public int NameReads { get; private set; }

    public Func<Task<ListServicesResponse>> ServicesReply { get; set; } =
        () => Task.FromResult(new ListServicesResponse { Services = SampleLan.Services() });

    public int PeerReads { get; private set; }

    public int ServiceReads { get; private set; }

    public Func<Task<ListFreeAddressesResponse>> FreeReply { get; set; } =
        () => Task.FromResult(new ListFreeAddressesResponse { Free = Device.Free(2, 3, 30, 31) });

    /// <summary>Answers RequestAddress; a task the test holds keeps the change in flight.</summary>
    public Func<uint, Task<RequestAddressResponse>> AddressReply { get; set; } =
        host => Task.FromResult(new RequestAddressResponse { Lease = Device.Lease(host) });

    public List<uint> AddressesRequested { get; } = [];

    public Func<Task<ListLocalServicesResponse>> LocalReply { get; set; } =
        () => Task.FromResult(new ListLocalServicesResponse { Services = Device.Sample() });

    /// <summary>Answers SetLocalServices; by default it saves the list as sent.</summary>
    public Func<IReadOnlyList<LocalService>, Task<SetLocalServicesResponse>> SetLocalReply
    {
        get;
        set;
    } = services => Task.FromResult(new SetLocalServicesResponse
    {
        Services = new LocalServiceList { Services = { services } },
    });

    public List<IReadOnlyList<LocalService>> LocalSaves { get; } = [];

    public int LocalReads { get; private set; }

    /// <summary>Each SetServiceLevel as (peer, port, level); a null level clears it.</summary>
    public List<(string Peer, uint Port, AccessLevel? Level)> LevelsSet { get; } = [];

    /// <summary>The hub each SetServiceLevel was for; null for every hub.</summary>
    public List<string?> LevelHubs { get; } = [];

    /// <summary>Answers SetServiceLevel instead of making the change.</summary>
    public Error? LevelRefusal { get; set; }

    /// <summary>Each adapter rule change as "prefer 10 ID", "never ID", "auto ID".</summary>
    public List<string> AdapterChanges { get; } = [];

    /// <summary>Answers adapter rule changes after the first <see cref="AdapterRefuseAfter"/>.</summary>
    public Error? AdapterRefusal { get; set; }

    public int AdapterRefuseAfter { get; set; }

    /// <summary>
    /// Each change to an app's own adapters as "C:\a.exe wifi eth", or "clear C:\a.exe".
    /// </summary>
    public List<string> AppAdapterChanges { get; } = [];

    public Error? AppAdapterRefusal { get; set; }

    public int AppAdapterReads { get; private set; }

    /// <summary>While set, the list of apps' adapters fails with it, as an older agent.</summary>
    public AgentException? AppAdapterFault { get; set; }

    /// <summary>The lists ListRules answers; the rule calls change them as the agent would.</summary>
    public RuleLists Rules { get; set; } = SampleRules.Lists();

    /// <summary>Answers a rule change instead of making it, such as a refusal.</summary>
    public Error? RuleRefusal { get; set; }

    public int RuleReads { get; private set; }

    /// <summary>While set, ListRules fails as with no agent on the pipe.</summary>
    public bool RulesUnavailable { get; set; }

    /// <summary>Each rule change as "add always example.com", "remove 198.51.100.7".</summary>
    public List<string> RuleChanges { get; } = [];

    /// <summary>
    /// The hub each add and update sent: an id, "" for the selected hub, null to say nothing.
    /// </summary>
    public List<string?> RuleHubs { get; } = [];

    /// <summary>Answers ImportRules; the flag is the dry run.</summary>
    public Func<byte[], bool, ImportRulesResponse> ImportRulesReply { get; set; } =
        (_, _) => new ImportRulesResponse { Report = new RuleImport { Added = new RuleCounts() } };

    public List<(byte[] Content, bool DryRun)> RuleImports { get; } = [];

    public ExportRulesResponse ExportRulesReply { get; set; } = new()
    {
        File = new ExportedFile { Name = "groupn-rules.txt" },
    };

    /// <summary>Answers CreateAdminChallenge; by default a challenge numbered in order.</summary>
    public Func<AdminAction, CreateAdminChallengeResponse> ChallengeReply { get; set; } =
        Admins.Challenge;

    /// <summary>Answers RunAdminAction for the challenge's action; by default it ran.</summary>
    public Func<AdminAction, Task<RunAdminActionResponse>> RunReply { get; set; } =
        action => Task.FromResult(new RunAdminActionResponse { Outcome = Admins.Outcome(action) });

    public Func<GetAuditLogResponse> AuditReply { get; set; } =
        () => new GetAuditLogResponse { Log = new AuditLog() };

    /// <summary>Answers GetServerSettings; by default the SNI with the CDN fallback off.</summary>
    public Func<GetServerSettingsResponse> SettingsReply { get; set; } =
        () => new GetServerSettingsResponse { Settings = Admins.Settings(cdn: null) };

    public int SettingsReads { get; private set; }

    /// <summary>Answers ExportDiagnostics; by default the fake agent's sample report.</summary>
    public Func<ExportDiagnosticsResponse> DiagnosticsReply { get; set; } =
        () => new ExportDiagnosticsResponse
        {
            Report = new DiagnosticsReport
            {
                FileName = "GrouPN-diagnostics-20261128-0930.txt",
                Text = "GrouPN diagnostics\nApp         GrouPN for Windows 0.1.0\n",
            },
        };

    /// <summary>While set, ExportDiagnostics fails as with no agent on the pipe.</summary>
    public bool DiagnosticsUnavailable { get; set; }

    /// <summary>The client named in each ExportDiagnostics, in order.</summary>
    public List<string> DiagnosticsClients { get; } = [];

    /// <summary>
    /// What GetUpdates answers. As fake-agent: on, never checked; SetAutoUpdate stores the flag
    /// and CheckForUpdates finds this version the newest, now.
    /// </summary>
    public Updates AgentUpdates { get; set; } = UpdateSamples.NeverChecked();

    /// <summary>While set, the update calls fail as on an agent before revision 10.</summary>
    public bool UpdatesOutdated { get; set; }

    /// <summary>While set, the update calls fail as with no agent on the pipe.</summary>
    public bool UpdatesUnavailable { get; set; }

    /// <summary>Answers SetAutoUpdate and CheckForUpdates instead of making the change.</summary>
    public Error? UpdateRefusal { get; set; }

    public int UpdateReads { get; private set; }

    public int UpdateChecks { get; private set; }

    /// <summary>Each SetAutoUpdate's flag, in order.</summary>
    public List<bool> AutoUpdatesSet { get; } = [];

    public AgentInfo AgentInfo { get; set; } = new() { Version = "0.1.2", ContractRevision = 9 };

    /// <summary>Every challenge asked for, in order.</summary>
    public List<AdminAction> Challenges { get; } = [];

    /// <summary>Each run's nonce and signature, in order.</summary>
    public List<(string Nonce, string Signature)> Runs { get; } = [];

    private readonly Dictionary<string, AdminAction> _open = [];

    public void Push(AgentStatus status) => _stream.Writer.TryWrite(status);

    /// <summary>Ends the current stream, with an error or as the agent closing it.</summary>
    public void EndStream(Exception? error = null)
    {
        _stream.Writer.TryComplete(error);
        _stream = Channel.CreateUnbounded<AgentStatus>();
    }

    public async IAsyncEnumerable<AgentStatus> WatchStatusAsync(
        [EnumeratorCancellation] CancellationToken cancellationToken)
    {
        Watches++;
        if (Unavailable)
        {
            throw new AgentUnavailableException("no agent", null);
        }
        var stream = _stream;
        await foreach (var status in stream.Reader.ReadAllAsync(cancellationToken))
        {
            yield return status;
        }
    }

    public Task<ConnectResponse> ConnectAsync(CancellationToken cancellationToken)
    {
        Connects++;
        return Task.FromResult(ConnectReply());
    }

    public Task<DisconnectResponse> DisconnectAsync(CancellationToken cancellationToken)
    {
        Disconnects++;
        return Task.FromResult(DisconnectReply());
    }

    public Task<SetProfileResponse> SetProfileAsync(
        Profile profile,
        CancellationToken cancellationToken)
    {
        ProfilesSet.Add(profile);
        return SetProfileReply();
    }

    public Task<SetExitResponse> SetExitAsync(Exit exit, CancellationToken cancellationToken)
    {
        ExitsSet.Add(exit);
        return SetExitReply();
    }

    public Task<ListPeersResponse> ListPeersAsync(CancellationToken cancellationToken)
    {
        PeerReads++;
        return PeersReply();
    }

    public Task<ListDevicesResponse> ListDevicesAsync(CancellationToken cancellationToken)
    {
        DeviceReads++;
        return DevicesReply();
    }

    public Task<ListPeerNamesResponse> ListPeerNamesAsync(CancellationToken cancellationToken)
    {
        NameReads++;
        return NamesReply();
    }

    public Task<ListServicesResponse> ListServicesAsync(CancellationToken cancellationToken)
    {
        ServiceReads++;
        return ServicesReply();
    }

    public Task<ListFreeAddressesResponse> ListFreeAddressesAsync(
        CancellationToken cancellationToken) =>
        FreeReply();

    public Task<RequestAddressResponse> RequestAddressAsync(
        uint host,
        CancellationToken cancellationToken)
    {
        AddressesRequested.Add(host);
        return AddressReply(host);
    }

    public Task<ListLocalServicesResponse> ListLocalServicesAsync(
        CancellationToken cancellationToken)
    {
        LocalReads++;
        return LocalReply();
    }

    public Task<SetLocalServicesResponse> SetLocalServicesAsync(
        IEnumerable<LocalService> services,
        CancellationToken cancellationToken)
    {
        var sent = services.Select(service => service.Clone()).ToList();
        LocalSaves.Add(sent);
        return SetLocalReply(sent);
    }

    public Task<SetServiceLevelResponse> SetServiceLevelAsync(
        string peer,
        Transport transport,
        uint port,
        AccessLevel? level,
        string? profile,
        CancellationToken cancellationToken)
    {
        LevelsSet.Add((peer, port, level));
        LevelHubs.Add(profile);
        return Task.FromResult(LevelRefusal is { } refusal
            ? new SetServiceLevelResponse { Error = refusal }
            : new SetServiceLevelResponse { Done = new Done() });
    }

    public Task<SetAdapterRuleResponse> SetAdapterRuleAsync(
        string id,
        AdapterRule rule,
        CancellationToken cancellationToken)
    {
        var word = rule.Kind == AdapterRuleKind.Never ? "never" : $"prefer {rule.Priority}";
        AdapterChanges.Add($"{word} {id}");
        if (AdapterRefusal is { } refusal && AdapterChanges.Count > AdapterRefuseAfter)
        {
            return Task.FromResult(new SetAdapterRuleResponse { Error = refusal });
        }
        return Task.FromResult(new SetAdapterRuleResponse
        {
            Entry = new AdapterRuleEntry { Id = id, Rule = rule.Clone() },
        });
    }

    public Task<ClearAdapterRuleResponse> ClearAdapterRuleAsync(
        string id,
        CancellationToken cancellationToken)
    {
        AdapterChanges.Add($"auto {id}");
        return Task.FromResult(AdapterRefusal is { } refusal && AdapterChanges.Count > AdapterRefuseAfter
            ? new ClearAdapterRuleResponse { Error = refusal }
            : new ClearAdapterRuleResponse { Cleared = true });
    }

    public Task<ListAdapterExceptionsResponse> ListAppAdaptersAsync(
        CancellationToken cancellationToken)
    {
        AppAdapterReads++;
        return AppAdapterFault is { } fault
            ? Task.FromException<ListAdapterExceptionsResponse>(fault)
            : Task.FromResult(new ListAdapterExceptionsResponse
            {
                Exceptions = new AdapterExceptions(),
            });
    }

    public Task<SetAdapterExceptionResponse> SetAppAdaptersAsync(
        AdapterException wanted,
        CancellationToken cancellationToken)
    {
        AppAdapterChanges.Add(string.Join(' ', [wanted.App, .. wanted.Adapters]));
        return Task.FromResult(AppAdapterRefusal is { } refusal
            ? new SetAdapterExceptionResponse { Error = refusal }
            : new SetAdapterExceptionResponse { Exception = wanted.Clone() });
    }

    public Task<ClearAdapterExceptionResponse> ClearAppAdaptersAsync(
        string app,
        CancellationToken cancellationToken)
    {
        AppAdapterChanges.Add($"clear {app}");
        return Task.FromResult(AppAdapterRefusal is { } refusal
            ? new ClearAdapterExceptionResponse { Error = refusal }
            : new ClearAdapterExceptionResponse { Cleared = true });
    }

    public Task<ListRulesResponse> ListRulesAsync(CancellationToken cancellationToken)
    {
        RuleReads++;
        return RulesUnavailable
            ? Task.FromException<ListRulesResponse>(new AgentUnavailableException("no agent", null))
            : Task.FromResult(new ListRulesResponse { Rules = Rules.Clone() });
    }

    public Task<AddRuleResponse> AddRuleAsync(
        RuleList list,
        string value,
        DomainMatch match,
        string? profile,
        CancellationToken cancellationToken)
    {
        RuleChanges.Add($"add {Word(list)} {value}");
        RuleHubs.Add(profile);
        if (RuleRefusal is { } refusal)
        {
            return Task.FromResult(new AddRuleResponse { Error = refusal });
        }
        var rule = SampleRules.Via(SampleRules.Parse(value, match), profile);
        Of(list).Add(rule);
        return Task.FromResult(new AddRuleResponse { Rule = rule });
    }

    public Task<UpdateRuleResponse> UpdateRuleAsync(
        RoutingRule rule,
        RuleList list,
        string value,
        DomainMatch match,
        string? profile,
        CancellationToken cancellationToken)
    {
        RuleChanges.Add($"update {RuleText.Value(rule)} to {Word(list)} {value}");
        RuleHubs.Add(profile);
        if (RuleRefusal is { } refusal)
        {
            return Task.FromResult(new UpdateRuleResponse { Error = refusal });
        }
        var (from, kept) = Kept(rule);
        var via = list == RuleList.Never ? "" : profile ?? (kept.HasProfile ? kept.Profile : "");
        var updated = SampleRules.Via(SampleRules.Parse(value, match), via);
        if (from == list)
        {
            Of(list)[Of(list).IndexOf(kept)] = updated;
        }
        else
        {
            Of(from).Remove(kept);
            Of(list).Add(updated);
        }
        return Task.FromResult(new UpdateRuleResponse { Rule = updated });
    }

    public Task<RemoveRuleResponse> RemoveRuleAsync(
        RoutingRule rule,
        CancellationToken cancellationToken)
    {
        RuleChanges.Add($"remove {RuleText.Value(rule)}");
        if (RuleRefusal is { } refusal)
        {
            return Task.FromResult(new RemoveRuleResponse { Error = refusal });
        }
        var (from, kept) = Kept(rule);
        Of(from).Remove(kept);
        return Task.FromResult(new RemoveRuleResponse { RemovedFrom = from });
    }

    public Task<ImportRulesResponse> ImportRulesAsync(
        ReadOnlyMemory<byte> content,
        bool dryRun,
        CancellationToken cancellationToken)
    {
        RuleImports.Add((content.ToArray(), dryRun));
        return Task.FromResult(ImportRulesReply(content.ToArray(), dryRun));
    }

    public Task<ExportRulesResponse> ExportRulesAsync(CancellationToken cancellationToken) =>
        Task.FromResult(ExportRulesReply);

    private Google.Protobuf.Collections.RepeatedField<RoutingRule> Of(RuleList list) =>
        list == RuleList.Never ? Rules.Never : Rules.Always;

    /// <summary>The kept rule that covers what <paramref name="rule"/> does, whatever its hub.</summary>
    private (RuleList List, RoutingRule Rule) Kept(RoutingRule rule)
    {
        bool Matches(RoutingRule kept) =>
            SampleRules.Via(kept.Clone(), "").Equals(SampleRules.Via(rule.Clone(), ""));
        return Rules.Always.FirstOrDefault(Matches) is { } always
            ? (RuleList.Always, always)
            : (RuleList.Never, Rules.Never.First(Matches));
    }

    private static string Word(RuleList list) => list == RuleList.Never ? "never" : "always";

    public Task<PreviewBundleResponse> PreviewBundleAsync(
        ReadOnlyMemory<byte> bundle,
        CancellationToken cancellationToken)
    {
        Previews++;
        return Task.FromResult(PreviewReply(bundle.ToArray()));
    }

    public Task<ImportBundleResponse> ImportBundleAsync(
        ReadOnlyMemory<byte> bundle,
        Profile startProfile,
        bool connect,
        string? name,
        CancellationToken cancellationToken)
    {
        LastImport = (startProfile, connect);
        ImportNames.Add(name);
        return Task.FromResult(ImportReply());
    }

    public async Task<ConnectProfileResponse> ConnectProfileAsync(
        string profile,
        CancellationToken cancellationToken) =>
        await ChangeHub($"connect {profile}") is { } error
            ? new ConnectProfileResponse { Error = error }
            : new ConnectProfileResponse { Done = new Done() };

    public async Task<DisconnectProfileResponse> DisconnectProfileAsync(
        string profile,
        CancellationToken cancellationToken) =>
        await ChangeHub($"disconnect {profile}") is { } error
            ? new DisconnectProfileResponse { Error = error }
            : new DisconnectProfileResponse { Done = new Done() };

    public async Task<SelectProfileResponse> SelectProfileAsync(
        string profile,
        CancellationToken cancellationToken) =>
        await ChangeHub($"select {profile}") is { } error
            ? new SelectProfileResponse { Error = error }
            : new SelectProfileResponse { Done = new Done() };

    public async Task<RenameProfileResponse> RenameProfileAsync(
        string profile,
        string name,
        CancellationToken cancellationToken) =>
        await ChangeHub($"rename {profile} to {name}") is { } error
            ? new RenameProfileResponse { Error = error }
            : new RenameProfileResponse { Name = name };

    public async Task<RemoveProfileResponse> RemoveProfileAsync(
        string profile,
        CancellationToken cancellationToken) =>
        await ChangeHub($"remove {profile}") is { } error
            ? new RemoveProfileResponse { Error = error }
            : new RemoveProfileResponse { Done = new Done() };

    private Task<Error?> ChangeHub(string change)
    {
        HubChanges.Add(change);
        return HubReply();
    }

    public Task<CreateAdminChallengeResponse> CreateAdminChallengeAsync(
        AdminAction action,
        CancellationToken cancellationToken)
    {
        Challenges.Add(action.Clone());
        var reply = ChallengeReply(action);
        if (reply.Challenge is { } challenge)
        {
            _open[challenge.Nonce] = action.Clone();
        }
        return Task.FromResult(reply);
    }

    public Task<RunAdminActionResponse> RunAdminActionAsync(
        string nonce,
        string signature,
        CancellationToken cancellationToken)
    {
        Runs.Add((nonce, signature));
        return _open.Remove(nonce, out var action)
            ? RunReply(action)
            : Task.FromResult(new RunAdminActionResponse
            {
                Error = Admins.Refused(new ApiError
                {
                    ChallengeUnknown = new ApiError.Types.ChallengeUnknown(),
                }),
            });
    }

    public Task<GetAuditLogResponse> GetAuditLogAsync(
        uint limit,
        CancellationToken cancellationToken) =>
        Task.FromResult(AuditReply());

    public Task<GetServerSettingsResponse> GetServerSettingsAsync(
        CancellationToken cancellationToken)
    {
        SettingsReads++;
        return Task.FromResult(SettingsReply());
    }

    public Task<ExportDiagnosticsResponse> ExportDiagnosticsAsync(
        string client,
        CancellationToken cancellationToken)
    {
        DiagnosticsClients.Add(client);
        if (DiagnosticsUnavailable)
        {
            throw new AgentUnavailableException("no agent", null);
        }
        return Task.FromResult(DiagnosticsReply());
    }

    public Task<GetAgentInfoResponse> GetAgentInfoAsync(CancellationToken cancellationToken) =>
        Task.FromResult(new GetAgentInfoResponse { Info = AgentInfo.Clone() });

    public Task<GetUpdatesResponse> GetUpdatesAsync(CancellationToken cancellationToken)
    {
        UpdateReads++;
        return UpdateFault() is { } fault
            ? Task.FromException<GetUpdatesResponse>(fault)
            : Task.FromResult(new GetUpdatesResponse { Updates = AgentUpdates.Clone() });
    }

    public Task<SetAutoUpdateResponse> SetAutoUpdateAsync(
        bool enabled,
        CancellationToken cancellationToken)
    {
        AutoUpdatesSet.Add(enabled);
        if (UpdateFault() is { } fault)
        {
            return Task.FromException<SetAutoUpdateResponse>(fault);
        }
        if (UpdateRefusal is { } refusal)
        {
            return Task.FromResult(new SetAutoUpdateResponse { Error = refusal });
        }
        AgentUpdates.Enabled = enabled;
        return Task.FromResult(new SetAutoUpdateResponse { Done = new Done() });
    }

    /// <summary>Each SetLanDirect the app sent.</summary>
    public List<bool> LanDirectSet { get; } = [];

    /// <summary>Answers SetLanDirect; by default it is done.</summary>
    public Func<Task<SetLanDirectResponse>> LanDirectReply { get; set; } =
        () => Task.FromResult(new SetLanDirectResponse { Done = new Done() });

    public Task<SetLanDirectResponse> SetLanDirectAsync(
        bool enabled,
        CancellationToken cancellationToken)
    {
        LanDirectSet.Add(enabled);
        return LanDirectReply();
    }

    public Task<CheckForUpdatesResponse> CheckForUpdatesAsync(CancellationToken cancellationToken)
    {
        UpdateChecks++;
        if (UpdateFault() is { } fault)
        {
            return Task.FromException<CheckForUpdatesResponse>(fault);
        }
        if (UpdateRefusal is { } refusal)
        {
            return Task.FromResult(new CheckForUpdatesResponse { Error = refusal });
        }
        AgentUpdates.LatestVersion = AgentUpdates.InstalledVersion;
        AgentUpdates.LastCheck = UpdateSamples.Outcome(UpdateResult.UpToDate, minutesAgo: 0);
        return Task.FromResult(new CheckForUpdatesResponse { Done = new Done() });
    }

    private Exception? UpdateFault() =>
        UpdatesOutdated ? new AgentOutdatedException("unimplemented", null)
            : UpdatesUnavailable ? new AgentUnavailableException("no agent", null)
            : null;
}

/// <summary>Automatic updates as the agent answers them, at <see cref="FixedTime"/>.</summary>
internal static class UpdateSamples
{
    public const string Installed = "0.2.0";

    /// <summary>On, this version, and no check yet.</summary>
    public static Updates NeverChecked() =>
        new() { Enabled = true, InstalledVersion = Installed };

    /// <summary>The last check, 12 minutes ago, ended with <paramref name="result"/>.</summary>
    public static Updates Checked(UpdateResult result, string? version = null)
    {
        var updates = NeverChecked();
        updates.LastCheck = Outcome(result, minutesAgo: 12, version);
        if (version is not null)
        {
            updates.LatestVersion = version;
        }
        return updates;
    }

    /// <summary>An outcome with the agent's own sentence, which the app never shows.</summary>
    public static UpdateOutcome Outcome(
        UpdateResult result,
        int minutesAgo,
        string? version = null)
    {
        var outcome = new UpdateOutcome
        {
            At = Timestamp.FromDateTimeOffset(FixedTime.Now.AddMinutes(-minutesAgo)),
            Result = result,
            Detail = "The agent's own words.",
        };
        if (version is not null)
        {
            outcome.Version = version;
        }
        return outcome;
    }
}

/// <summary>An SSH agent in memory with fixed keys and a signature of zeros.</summary>
internal sealed class FakeSshAgent : ISshAgent
{
    public static readonly SshKey Ed25519 = Key(SshKey.Ed25519Name, 1, "you@laptop-07");

    public static readonly SshKey Hardware = Key(SshKey.SkEd25519Name, 2, "");

    public List<SshKey> Keys { get; } = [Ed25519, Hardware];

    /// <summary>While set, every request fails as with no agent on the pipe.</summary>
    public bool Unavailable { get; set; }

    /// <summary>While set, every signature is refused, as when a touch never came.</summary>
    public bool Refuses { get; set; }

    /// <summary>The data each signature was asked over, in order.</summary>
    public List<byte[]> Signed { get; } = [];

    public static byte[] Signature { get; } =
        new SshWriter().String(SshKey.Ed25519Name).String(new byte[64]).ToArray();

    public Task<IReadOnlyList<SshKey>> ListKeysAsync(CancellationToken cancellationToken) =>
        Unavailable
            ? throw new SshAgentException("no agent", unavailable: true)
            : Task.FromResult<IReadOnlyList<SshKey>>([.. Keys]);

    public Task<byte[]> SignAsync(SshKey key, byte[] data, CancellationToken cancellationToken)
    {
        if (Unavailable || Refuses)
        {
            throw new SshAgentException("refused", Unavailable);
        }
        Signed.Add(data);
        return Task.FromResult(Signature);
    }

    /// <summary>A key blob of the right shape: the algorithm name and a 32-byte key.</summary>
    public static SshKey Key(string algorithm, byte fill, string comment)
    {
        var blob = new SshWriter().String(algorithm).String(Enumerable.Repeat(fill, 32).ToArray());
        if (algorithm == SshKey.SkEd25519Name)
        {
            blob.String("ssh:");
        }
        return SshKey.FromBlob(blob.ToArray(), comment)!;
    }
}

/// <summary>Records what would be saved, and answers as the test sets.</summary>
internal sealed class FakeSaver : IFileSaver
{
    public SaveResult Result { get; set; } = SaveResult.Saved;

    public List<IReadOnlyList<ExportedFile>> Saves { get; } = [];

    public Task<SaveResult> SaveAsync(IReadOnlyList<ExportedFile> files)
    {
        Saves.Add(files);
        return Task.FromResult(Result);
    }
}

/// <summary>A clock the test moves forward.</summary>
internal sealed class MovableTime : TimeProvider
{
    public DateTimeOffset Now { get; set; } = FixedTime.Now;

    public override DateTimeOffset GetUtcNow() => Now;

    public override TimeZoneInfo LocalTimeZone => TimeZoneInfo.Utc;
}

/// <summary>Builds the Admin page on fakes, and unlocks it as a user would.</summary>
internal sealed class AdminFixture(
    FakeGateway gateway,
    FakeSshAgent agent,
    FakeSaver saver,
    FakeClipboard clipboard,
    TimeProvider clock)
{
    public AdminViewModel NewAdmin() => new(gateway, agent, saver, clipboard, clock);

    /// <summary>Connected in Full, the page open, unlocked with the first key: the hub.</summary>
    public async Task<AdminViewModel> UnlockedAdmin()
    {
        var admin = NewAdmin();
        admin.Apply(Statuses.Connected());
        admin.Open();
        await Wait.Until(() => admin.SelectedKey is not null);
        await admin.UnlockCommand.ExecuteAsync(null);
        await Wait.Until(() => admin.Section == AdminSection.Hub);
        return admin;
    }
}

/// <summary>Admin challenges and outcomes as the agent relays them.</summary>
internal static class Admins
{
    private static int _issued;

    public static CreateAdminChallengeResponse Challenge(AdminAction action)
    {
        var number = Interlocked.Increment(ref _issued);
        return new CreateAdminChallengeResponse
        {
            Challenge = new AdminChallenge
            {
                Nonce = $"nonce-{number}",
                Action = action,
                Message = $"GrouPN admin challenge v1\nnonce: nonce-{number}\n",
            },
        };
    }

    public static AdminOutcome Outcome(AdminAction action) =>
        action.ActionCase switch
        {
            AdminAction.ActionOneofCase.AddPeer => new AdminOutcome
            {
                PeerAdded = new AdminOutcome.Types.PeerAdded { Peer = action.AddPeer.Peer },
            },
            AdminAction.ActionOneofCase.RevokePeer => new AdminOutcome
            {
                PeerRevoked = new AdminOutcome.Types.PeerRevoked { Name = action.RevokePeer.Name },
            },
            AdminAction.ActionOneofCase.ReaddressPeer => new AdminOutcome
            {
                PeerReaddressed = new AdminOutcome.Types.PeerReaddressed
                {
                    Lease = new AddressLease
                    {
                        Peer = action.ReaddressPeer.Name,
                        Host = action.ReaddressPeer.Host,
                    },
                },
            },
            AdminAction.ActionOneofCase.ExportBundle => new AdminOutcome
            {
                BundleExported = new AdminOutcome.Types.BundleExported
                {
                    Files =
                    {
                        new ExportedFile
                        {
                            Name = $"{action.ExportBundle.Name}.groupn",
                            Content = Google.Protobuf.ByteString.CopyFromUtf8("fake"),
                        },
                    },
                },
            },
            AdminAction.ActionOneofCase.SetPeerServices => new AdminOutcome
            {
                PeerServicesSet = new AdminOutcome.Types.PeerServicesSet
                {
                    Name = action.SetPeerServices.Name,
                },
            },
            AdminAction.ActionOneofCase.SetRealitySni or AdminAction.ActionOneofCase.SetCdn =>
                new AdminOutcome { SettingsChanged = new AdminOutcome.Types.SettingsChanged() },
            _ => new AdminOutcome { Unlocked = new AdminOutcome.Types.Unlocked() },
        };

    public const string OnStep = "sudo groupn-server install-cdn-unit";

    /// <summary>The design's SNI, with the CDN fallback as given.</summary>
    public static ServerSettings Settings(CdnSettings? cdn) =>
        new() { RealitySni = "www.example.com", Cdn = cdn };

    public static CdnSettings Cdn(string domain = "cdn.example.com", uint port = 2053) =>
        new() { Domain = domain, OriginPort = port, Edge = "198.51.100.7" };

    public static Error Refused(ApiError reason) => new() { Server = reason };

    public static Error KeyNotAdmin() =>
        Refused(new ApiError { KeyNotAdmin = new ApiError.Types.KeyNotAdmin() });
}

internal sealed class FakeClipboard : IClipboard
{
    public string? Text { get; private set; }

    public void SetText(string text) => Text = text;
}

/// <summary>A delay that ends only when the test releases it, or its token is cancelled.</summary>
internal sealed class ManualDelay
{
    private readonly List<TaskCompletionSource> _waits = [];
    private readonly List<(TimeSpan Duration, TaskCompletionSource Wait)> _timed = [];

    /// <summary>The duration of each wait not yet over, in the order they began.</summary>
    public IReadOnlyList<TimeSpan> PendingDurations
    {
        get
        {
            lock (_waits)
            {
                return [.. _timed.Where(t => !t.Wait.Task.IsCompleted).Select(t => t.Duration)];
            }
        }
    }

    public int Pending
    {
        get
        {
            lock (_waits)
            {
                return _waits.Count(wait => !wait.Task.IsCompleted);
            }
        }
    }

    public Task Wait(TimeSpan duration, CancellationToken cancellationToken)
    {
        var wait = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        cancellationToken.Register(() => wait.TrySetCanceled(cancellationToken));
        lock (_waits)
        {
            _waits.Add(wait);
            _timed.Add((duration, wait));
        }
        return wait.Task;
    }

    /// <summary>Ends the waits of exactly <paramref name="duration"/> not yet over.</summary>
    public void Release(TimeSpan duration)
    {
        lock (_waits)
        {
            foreach (var (_, wait) in _timed.Where(t => t.Duration == duration))
            {
                wait.TrySetResult();
            }
        }
    }

    public void ReleaseAll()
    {
        lock (_waits)
        {
            foreach (var wait in _waits)
            {
                wait.TrySetResult();
            }
        }
    }
}

/// <summary>A clock stopped at 2026-11-28 09:30 UTC, in UTC.</summary>
internal sealed class FixedTime : TimeProvider
{
    public static readonly DateTimeOffset Now = new(2026, 11, 28, 9, 30, 0, TimeSpan.Zero);

    public override DateTimeOffset GetUtcNow() => Now;

    public override TimeZoneInfo LocalTimeZone => TimeZoneInfo.Utc;
}

/// <summary>Statuses as the agent sends them, with the design's sample values.</summary>
internal static class Statuses
{
    public static readonly Timestamp At0914 =
        Timestamp.FromDateTimeOffset(new DateTimeOffset(2026, 11, 28, 9, 14, 0, TimeSpan.Zero));

    public static Selection Full => new() { Profile = Profile.Full, Exit = Exit.Reality };

    public static AgentStatus FirstRun() =>
        new()
        {
            Connection = new ConnectionState { Off = new ConnectionState.Types.Off() },
            Routes = new Routes(),
            Rules = new RuleCounts(),
        };

    public static AgentStatus Off(uint always = 0, uint never = 0)
    {
        var routes = new Routes { Internet = RouteState.Direct };
        if (always > 0)
        {
            routes.Always = RouteState.Through;
        }
        return WithProfile(
            new ConnectionState { Off = new ConnectionState.Types.Off() },
            routes,
            always,
            never);
    }

    public static AgentStatus Connecting() =>
        WithProfile(
            new ConnectionState
            {
                Connecting = new ConnectionState.Types.Connecting { Selection = Full },
            },
            new Routes { Lan = RouteState.Waiting, Internet = RouteState.Waiting },
            0,
            0);

    public static AgentStatus Connected(uint always = 3, uint never = 2, Timestamp? since = null)
    {
        var routes = new Routes { Lan = RouteState.Through, Internet = RouteState.Through };
        if (always > 0)
        {
            routes.Always = RouteState.Through;
        }
        if (never > 0)
        {
            routes.Never = RouteState.Direct;
        }
        return WithProfile(
            new ConnectionState
            {
                Connected = new ConnectionState.Types.Connected
                {
                    Selection = Full,
                    Since = since ?? At0914,
                },
            },
            routes,
            always,
            never);
    }

    public static AgentStatus Reconnecting() =>
        WithProfile(
            new ConnectionState
            {
                Reconnecting = new ConnectionState.Types.Reconnecting
                {
                    Selection = Full,
                    Since = At0914,
                },
            },
            new Routes { Lan = RouteState.Waiting, Internet = RouteState.Waiting },
            0,
            0);

    /// <summary>The status with the CDN exit route offered as well as REALITY.</summary>
    public static AgentStatus WithCdn(AgentStatus status)
    {
        status.Exits.Add(Exit.Cdn);
        return status;
    }

    /// <summary>The status with another profile and exit route, wherever it names them.</summary>
    public static AgentStatus Selecting(AgentStatus status, Profile profile, Exit exit)
    {
        var selection = new Selection { Profile = profile, Exit = exit };
        status.Selection = selection;
        var connection = status.Connection;
        switch (connection.StateCase)
        {
            case ConnectionState.StateOneofCase.Connecting:
                connection.Connecting.Selection = selection;
                break;
            case ConnectionState.StateOneofCase.Connected:
                connection.Connected.Selection = selection;
                break;
            case ConnectionState.StateOneofCase.Reconnecting:
                connection.Reconnecting.Selection = selection;
                break;
            case ConnectionState.StateOneofCase.Down:
                connection.Down.Selection = selection;
                break;
        }
        return status;
    }

    public static AgentStatus Down(uint always = 3, uint never = 2)
    {
        var routes = new Routes { Lan = RouteState.Unreachable, Internet = RouteState.Waiting };
        if (always > 0)
        {
            routes.Always = RouteState.Bypassed;
        }
        if (never > 0)
        {
            routes.Never = RouteState.Direct;
        }
        return WithProfile(
            new ConnectionState
            {
                Down = new ConnectionState.Types.Down { Selection = Full, Since = At0914 },
            },
            routes,
            always,
            never);
    }

    /// <summary>
    /// The fake agent's healthy check at <see cref="FixedTime.Now"/>: a handshake 12 s ago, the
    /// stream flowing, wgframe running.
    /// </summary>
    public static HealthCheck Health()
    {
        var now = FixedTime.Now;
        Timestamp Ago(int seconds) => Timestamp.FromDateTimeOffset(now.AddSeconds(-seconds));
        return new HealthCheck
        {
            CheckedAt = Timestamp.FromDateTimeOffset(now.AddSeconds(5)),
            Tunnel = new TunnelHealth
            {
                Up = true,
                Mtu = 60000,
                LatestHandshake = Ago(12),
                ReceivedBytes = 1_288_490_188,
                SentBytes = 402_653_184,
                Stream = new StreamHealth { Flowing = new StreamHealth.Types.Flowing() },
            },
            FramePort = new PortHealth { Listening = new PortHealth.Types.Listening() },
            Processes =
            {
                new ProcessEntry
                {
                    Name = "wgframe",
                    Health = new ProcessHealth
                    {
                        Running = new ProcessHealth.Types.Running { Restarts24H = 0 },
                    },
                },
            },
            Exit = new ExitHealth { Exit = Exit.Reality, LastSuccess = Ago(12) },
            RouterTunUp = true,
        };
    }

    /// <summary>The status with <paramref name="health"/> as its latest check.</summary>
    public static AgentStatus With(AgentStatus status, HealthCheck health)
    {
        status.Health = health;
        return status;
    }

    /// <summary>Connected while wgframe keeps stopping, as fake-agent's crash loop.</summary>
    public static AgentStatus CrashLoop()
    {
        var health = Health();
        health.Processes[0].Health = new ProcessHealth
        {
            CrashLoop = new ProcessHealth.Types.CrashLoop { Restarts24H = 7 },
        };
        return With(Connected(), health);
    }

    /// <summary>
    /// Reconnecting while the stream sends with no reply since <paramref name="sendOnlyFor"/>
    /// seconds ago, the reconnect naming <paramref name="cause"/>.
    /// </summary>
    public static AgentStatus StaleStream(int sendOnlyFor, ReconnectCause? cause)
    {
        var status = Reconnecting();
        if (cause is { } named)
        {
            status.Connection.Reconnecting.Cause = named;
        }
        var health = Health();
        health.Tunnel.Stream = new StreamHealth
        {
            SendOnly = new StreamHealth.Types.SendOnly
            {
                Since = Timestamp.FromDateTimeOffset(FixedTime.Now.AddSeconds(-sendOnlyFor)),
            },
        };
        return With(status, health);
    }

    private static AgentStatus WithProfile(
        ConnectionState connection,
        Routes routes,
        uint always,
        uint never) =>
        new()
        {
            Connection = connection,
            Selection = Full,
            Exits = { Exit.Reality },
            Routes = routes,
            Rules = new RuleCounts { Always = always, Never = never },
            Address = "10.66.0.21",
        };
}

internal static class Bundles
{
    public static BundleSummary Node() =>
        new()
        {
            Peer = new Peer
            {
                Name = "laptop-07",
                Kind = DeviceKind.Node,
                Host = new OverlayHost { Number = 21, Address = "10.66.0.21" },
            },
            Exits = { Exit.Reality },
        };

    /// <summary>A bundle for the hub with that id, as contract revision 25 reads one.</summary>
    public static BundleSummary For(string id, string name, string network)
    {
        var summary = Node();
        summary.Peer.Host.Address = $"{network}.30";
        summary.Hub = new BundleHub { Id = id, Name = name, Overlay = $"{network}.0/24" };
        return summary;
    }

    public static Error AgentError(AgentError error) => new() { Agent = error };
}

/// <summary>
/// The design's sample LAN as the server lists it, at <see cref="FixedTime"/>: this device
/// (laptop-07) and five peers, with one service in each state and one of this device's own.
/// </summary>
internal static class SampleLan
{
    public static Timestamp At(int hour, int minute, int second = 0) =>
        Timestamp.FromDateTimeOffset(
            new DateTimeOffset(2026, 11, 28, hour, minute, second, TimeSpan.Zero));

    public static Presence Online(Timestamp handshake) =>
        new() { Online = new Presence.Types.Online { LastHandshake = handshake } };

    public static Presence Offline(Timestamp? lastSeen) =>
        new() { Offline = new Presence.Types.Offline { LastSeen = lastSeen } };

    public static PeerStatus Peer(
        string name,
        DeviceKind kind,
        uint host,
        Presence presence,
        params string[] subnets) =>
        new()
        {
            Peer = new GrouPN.Agent.V1.Peer
            {
                Name = name,
                Kind = kind,
                Host = new OverlayHost { Number = host, Address = $"10.66.0.{host}" },
                Subnets = { subnets },
            },
            Presence = presence,
        };

    public static PeerList Peers() =>
        new()
        {
            Peers =
            {
                Peer("laptop-07", DeviceKind.Node, 21, Online(At(9, 29, 55))),
                Peer("phone-03", DeviceKind.App, 25, Offline(At(7, 30))),
                Peer("desk-01", DeviceKind.Node, 22, Online(At(9, 29, 48))),
                Peer("laptop-02", DeviceKind.Node, 23, Online(At(9, 28, 50))),
                Peer("nas-04", DeviceKind.Node, 24, Online(At(9, 29, 12)), "192.168.50.0/24"),
                GroupnPhone(Peer("phone-05", DeviceKind.App, 26, Online(At(9, 29, 30)))),
            },
        };

    /// <summary>The phone with GrouPN's app instead of sing-box.</summary>
    private static PeerStatus GroupnPhone(PeerStatus phone)
    {
        phone.Peer.GroupnApp = true;
        return phone;
    }

    public static Reachability Reachable() =>
        new() { Reachable = new Reachability.Types.Reachable { CheckedAt = At(9, 29) } };

    public static Reachability Unreachable() =>
        new() { Unreachable = new Reachability.Types.Unreachable { CheckedAt = At(9, 2) } };

    public static Reachability Checking() =>
        new() { Checking = new Reachability.Types.Checking() };

    public static Reachability NotChecked() =>
        new() { NotChecked = new Reachability.Types.NotChecked() };

    public static ServiceEntry Service(
        string peer,
        string name,
        Transport transport,
        uint port,
        Reachability reachability) =>
        new()
        {
            Peer = peer,
            Service = new ServiceSpec { Name = name, Transport = transport, Port = port },
            Reachability = reachability,
        };

    public static ServiceList Services() =>
        new()
        {
            Services =
            {
                Service("nas-04", "File share", Transport.Tcp, 445, Reachable()),
                Service("nas-04", "Photos web app", Transport.Tcp, 8080, Unreachable()),
                Service("nas-04", "Media server", Transport.Tcp, 8096, Checking()),
                Service("desk-01", "Remote desktop", Transport.Tcp, 3389, Reachable()),
                Service("desk-01", "SSH", Transport.Tcp, 22, Reachable()),
                Service("laptop-07", "Game server", Transport.Udp, 27015, NotChecked()),
            },
        };
}

/// <summary>The design's rules: "3 always via VPN, 2 never via VPN".</summary>
internal static class SampleRules
{
    public static RuleLists Lists() =>
        new()
        {
            Always =
            {
                Parse("example.com"),
                Parse("intranet.example.org", DomainMatch.Exact),
                Parse("203.0.113.0/24"),
            },
            Never = { Parse("media.example.com"), Parse("198.51.100.7") },
        };

    /// <summary>A rule as the agent would store it; the test's value must be valid.</summary>
    public static RoutingRule Parse(string value, DomainMatch match = DomainMatch.WithSubdomains) =>
        RuleText.Parse(value, match).Rule
            ?? throw new ArgumentException($"not a rule: {value}", nameof(value));

    /// <summary>The rule through the hub with that id; "" or null for the selected hub.</summary>
    public static RoutingRule Via(RoutingRule rule, string? hub)
    {
        if (string.IsNullOrEmpty(hub))
        {
            rule.ClearProfile();
        }
        else
        {
            rule.Profile = hub;
        }
        return rule;
    }
}

/// <summary>
/// The design's three hubs: home, selected and connected; office, connected; and lab, off and on
/// home's network.
/// </summary>
internal static class SampleHubs
{
    public const string Home = "id-home";
    public const string Office = "id-office";
    public const string Lab = "id-lab";

    public static ConnectionState Up() => Statuses.Connected().Connection;

    public static ConnectionState IsOff() => new() { Off = new ConnectionState.Types.Off() };

    public static ConnectionState Starting() => Statuses.Connecting().Connection;

    public static ConnectionState Lost() => Statuses.Down().Connection;

    /// <summary>A hub as the agent lists it, its exit answering exactly while it is up.</summary>
    public static ProfileStatus Hub(
        string id,
        string name,
        uint slot,
        string network,
        ConnectionState connection)
    {
        var hub = new ProfileStatus
        {
            Id = id,
            Name = name,
            Overlay = $"{network}.0/24",
            Address = $"{network}.21",
            Slot = slot,
            Selected = slot == 0,
            Connection = connection,
        };
        if (connection.StateCase == ConnectionState.StateOneofCase.Connected)
        {
            hub.ExitUp = true;
        }
        else if (connection.StateCase == ConnectionState.StateOneofCase.Down)
        {
            hub.ExitUp = false;
        }
        return hub;
    }

    /// <summary><paramref name="status"/> on a device with the three hubs.</summary>
    public static AgentStatus On(
        AgentStatus status,
        ConnectionState? office = null,
        ConnectionState? lab = null)
    {
        status.Profiles.Add(Hub(Home, "home", 0, "10.66.0", status.Connection.Clone()));
        status.Profiles.Add(Hub(Office, "office", 1, "10.67.0", office ?? Up()));
        var third = Hub(Lab, "lab", 2, "10.68.0", lab ?? IsOff());
        third.Overlay = "10.66.0.0/24";
        status.Profiles.Add(third);
        status.MaxProfiles = 8;
        return status;
    }

    /// <summary>The three hubs with home connected in Full.</summary>
    public static AgentStatus Three(ConnectionState? office = null, ConnectionState? lab = null) =>
        On(Statuses.Connected(), office, lab);

    /// <summary>The same device after it selected another hub, listed first as the agent does.</summary>
    public static AgentStatus Selecting(AgentStatus status, string id)
    {
        foreach (var hub in status.Profiles)
        {
            hub.Selected = hub.Id == id;
        }
        var ordered = status.Profiles.OrderByDescending(hub => hub.Selected).ToList();
        status.Profiles.Clear();
        status.Profiles.Add(ordered);
        status.Address = ordered[0].Address;
        status.Connection = ordered[0].Connection.Clone();
        return status;
    }

    /// <summary>The device's only hub, which nothing on screen names.</summary>
    public static AgentStatus One()
    {
        var status = Statuses.Connected();
        status.Profiles.Add(Hub(Home, "home", 0, "10.66.0", status.Connection.Clone()));
        status.MaxProfiles = 8;
        return status;
    }

    public static ProfileStatus Of(AgentStatus status, string id) =>
        status.Profiles.Single(hub => hub.Id == id);

    public static Error Conflict(string detail) =>
        Bundles.AgentError(new AgentError
        {
            ProfileConflict = new AgentError.Types.ProfileConflict { Detail = detail },
        });
}

/// <summary>This device's address and services as the agent answers for them.</summary>
internal static class Device
{
    public static OverlayHost Host(uint host) =>
        new() { Number = host, Address = $"10.66.0.{host}" };

    public static FreeAddresses Free(params uint[] hosts) =>
        new() { Hosts = { hosts.Select(Host) } };

    public static AddressLease Lease(uint host) =>
        new() { Peer = "laptop-07", Host = Host(host), Since = SampleLan.At(9, 30) };

    public static Error Taken(uint host, string by) =>
        new()
        {
            Server = new ApiError
            {
                AddressTaken = new ApiError.Types.AddressTaken { Host = Host(host), By = by },
            },
        };

    public static LocalService Service(string name, Transport transport, uint port, bool on) =>
        new()
        {
            Service = new ServiceSpec { Name = name, Transport = transport, Port = port },
            Announced = on,
        };

    /// <summary>The design's two: Game server announced, Printer settings page not.</summary>
    public static LocalServiceList Sample() =>
        new()
        {
            Services =
            {
                Service("Game server", Transport.Udp, 27015, on: true),
                Service("Printer settings page", Transport.Tcp, 631, on: false),
            },
        };
}

internal sealed class FakeLauncher : ILauncher
{
    public List<Uri> Opened { get; } = [];

    public bool Succeeds { get; set; } = true;

    public Task<bool> OpenAsync(Uri uri)
    {
        Opened.Add(uri);
        return Task.FromResult(Succeeds);
    }
}

internal static class Wait
{
    /// <summary>Waits until a condition holds, failing the test after two seconds.</summary>
    public static async Task Until(Func<bool> condition)
    {
        var deadline = DateTime.UtcNow + TimeSpan.FromSeconds(2);
        while (!condition())
        {
            if (DateTime.UtcNow > deadline)
            {
                Assert.Fail("the condition did not hold within two seconds");
            }
            await Task.Delay(10);
        }
    }
}
