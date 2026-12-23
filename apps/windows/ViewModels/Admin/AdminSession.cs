using CommunityToolkit.Mvvm.ComponentModel;
using GrouPN.Agent.V1;
using GrouPN.ViewModels.Agent;

namespace GrouPN.ViewModels.Admin;

/// <summary>How an admin action ended: the server's outcome, or why it did not run.</summary>
/// <param name="Outcome">What the action did; null when it did not run.</param>
/// <param name="Error">Why it did not run, worded for the page; null when it ran.</param>
/// <param name="Refusal">The server's refusal, when it gave one.</param>
public sealed record AdminResult(AdminOutcome? Outcome, string? Error, ApiError? Refusal)
{
    public bool Succeeded => Outcome is not null;

    public static AdminResult Failed(string error, ApiError? refusal = null) =>
        new(null, error, refusal);
}

/// <summary>
/// Admin mode's lock and its signing. Every action asks the server for a challenge, has the SSH
/// agent sign the challenge's text with the unlocked key, and sends the signature back. The
/// server forgets an Unlock after 15 minutes for the audit log, so the session locks then too.
/// </summary>
public sealed partial class AdminSession : ObservableObject
{
    /// <summary>How long an Unlock lasts, as the server reads the audit log.</summary>
    public static readonly TimeSpan UnlockLifetime = TimeSpan.FromMinutes(15);

    /// <summary>
    /// How long the VPN may be out of LAN or Full before admin locks. Every add or revoke reloads
    /// the hub's sing-box, which drops this device's own stream for a few seconds.
    /// </summary>
    public static readonly TimeSpan ReconnectGrace = TimeSpan.FromSeconds(30);

    // A security key waits for a touch, and the challenge lives 60 s on the server.
    private static readonly TimeSpan SignTimeout = TimeSpan.FromSeconds(50);

    private readonly IAgentGateway _gateway;
    private readonly ISshAgent _agent;
    private readonly TimeProvider _clock;
    private DateTimeOffset _unlockedAt;
    private DateTimeOffset? _leftAt;

    public AdminSession(IAgentGateway gateway, ISshAgent agent, TimeProvider clock)
    {
        _gateway = gateway;
        _agent = agent;
        _clock = clock;
    }

    /// <summary>The key admin is unlocked with; null while locked.</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(IsUnlocked))]
    public partial SshKey? Key { get; private set; }

    public bool IsUnlocked => Key is not null;

    /// <summary>Why the session locked by itself; null after Unlock or the Lock button.</summary>
    [ObservableProperty]
    public partial string? LockReason { get; private set; }

    public ISshAgent Agent => _agent;

    /// <summary>
    /// Proves <paramref name="key"/> with the Unlock action. On success the session is unlocked
    /// with it; a key the server does not list is refused as KeyNotAdmin.
    /// </summary>
    public async Task<AdminResult> UnlockAsync(SshKey key)
    {
        var hub = HubTurn;
        var unlock = new AdminAction { Unlock = new AdminAction.Types.Unlock() };
        var result = await SignAndRunAsync(key, unlock);
        if (hub != HubTurn)
        {
            return AdminResult.Failed(Strings.AdminLockedHub);
        }
        if (result.Succeeded)
        {
            Key = key;
            LockReason = null;
            _unlockedAt = _clock.GetUtcNow();
            _leftAt = null;
        }
        return result;
    }

    /// <summary>
    /// Counts the selected hubs: an answer asked for in an earlier turn is of a hub that is no
    /// longer the selected one, and is dropped.
    /// </summary>
    internal int HubTurn { get; private set; }

    /// <summary>
    /// Another hub was selected. It has its own admins, so admin locks at once, and an unlock on
    /// its way does not unlock it.
    /// </summary>
    internal void ChangeHub()
    {
        HubTurn++;
        if (IsUnlocked)
        {
            Lock(Strings.AdminLockedHub);
        }
    }

    /// <summary>The VPN left LAN or Full; admin stays unlocked for now.</summary>
    public void Suspend() => _leftAt ??= _clock.GetUtcNow();

    /// <summary>
    /// The VPN is back in LAN or Full: locks when it was away longer than
    /// <see cref="ReconnectGrace"/>.
    /// </summary>
    public void Resume()
    {
        if (IsUnlocked && _leftAt is { } leftAt && _clock.GetUtcNow() - leftAt > ReconnectGrace)
        {
            Lock(Strings.AdminLockedDisconnected);
        }
        _leftAt = null;
    }

    /// <summary>Locks admin mode; <paramref name="reason"/> tells the unlock page why.</summary>
    public void Lock(string? reason = null)
    {
        // Pages react to the key; the reason must be there when they do.
        LockReason = reason;
        Key = null;
    }

    /// <summary>Locks once the Unlock is older than <see cref="UnlockLifetime"/>.</summary>
    public bool CheckExpiry()
    {
        if (IsUnlocked && _clock.GetUtcNow() - _unlockedAt >= UnlockLifetime)
        {
            Lock(Strings.AdminLockedExpired);
        }
        return IsUnlocked;
    }

    /// <summary>
    /// Runs <paramref name="action"/>, signed with the unlocked key. A refusal of the key itself
    /// locks the session, since every later action would be refused too.
    /// </summary>
    public async Task<AdminResult> RunAsync(AdminAction action)
    {
        if (!CheckExpiry() || Key is not { } key)
        {
            return AdminResult.Failed(LockReason ?? Strings.AdminLocked);
        }
        var hub = HubTurn;
        var result = await SignAndRunAsync(key, action);
        if (hub != HubTurn)
        {
            return AdminResult.Failed(Strings.AdminLockedHub);
        }
        if (result.Refusal?.CodeCase == ApiError.CodeOneofCase.KeyNotAdmin)
        {
            Lock(result.Error);
        }
        return result;
    }

    /// <summary>Reads the audit log, as <see cref="ReadAsync"/> reads.</summary>
    public Task<(AuditLog? Log, string? Error)> ReadAuditLogAsync(uint limit) =>
        ReadAsync(async () =>
        {
            var response = await _gateway.GetAuditLogAsync(limit, CancellationToken.None);
            return (response.Log, response.Error);
        });

    /// <summary>Reads the server's SNI and CDN fallback, as <see cref="ReadAsync"/> does.</summary>
    public Task<(ServerSettings? Settings, string? Error)> ReadServerSettingsAsync() =>
        ReadAsync(async () =>
        {
            var response = await _gateway.GetServerSettingsAsync(CancellationToken.None);
            return (response.Settings, response.Error);
        });

    /// <summary>
    /// Reads what the server answers only after a recent Unlock. An answer that admin is needed
    /// means the server's Unlock window passed, so the session locks.
    /// </summary>
    private async Task<(T? Value, string? Error)> ReadAsync<T>(
        Func<Task<(T? Value, Error? Error)>> read)
        where T : class
    {
        if (!CheckExpiry())
        {
            return (null, LockReason ?? Strings.AdminLocked);
        }
        var hub = HubTurn;
        try
        {
            var (value, error) = await read();
            if (hub != HubTurn)
            {
                return (null, Strings.AdminLockedHub);
            }
            if (error is not null)
            {
                if (error.Server?.CodeCase == ApiError.CodeOneofCase.AdminOnly)
                {
                    Lock(Strings.AdminLockedExpired);
                    return (null, Strings.AdminLockedExpired);
                }
                return (null, Names.For(error));
            }
            return (value, null);
        }
        catch (AgentException)
        {
            return (null, ProductInfo.Fill(Strings.ErrorUnavailable));
        }
    }

    private async Task<AdminResult> SignAndRunAsync(SshKey key, AdminAction action)
    {
        try
        {
            var asked = await _gateway.CreateAdminChallengeAsync(action, CancellationToken.None);
            if (asked.Error is { } refused)
            {
                return AdminResult.Failed(Names.For(refused), refused.Server);
            }
            var challenge = asked.Challenge;
            string signature;
            try
            {
                using var timeout = new CancellationTokenSource(SignTimeout);
                var data = SshSignature.SignedData(SshSignature.AdminNamespace, challenge.Message);
                var signed = await _agent.SignAsync(key, data, timeout.Token);
                signature = SshSignature.Armor(key.Blob, SshSignature.AdminNamespace, signed);
            }
            catch (Exception unsigned)
                when (unsigned is SshAgentException or OperationCanceledException)
            {
                return AdminResult.Failed(Strings.AdminNotSigned);
            }
            var ran = await _gateway.RunAdminActionAsync(
                challenge.Nonce,
                signature,
                CancellationToken.None);
            return ran.Error is { } runError
                ? AdminResult.Failed(Names.For(runError), runError.Server)
                : new AdminResult(ran.Outcome, null, null);
        }
        catch (AgentException)
        {
            return AdminResult.Failed(ProductInfo.Fill(Strings.ErrorUnavailable));
        }
    }
}
