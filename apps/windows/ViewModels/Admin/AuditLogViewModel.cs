using System.Globalization;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using GrouPN.Agent.V1;

namespace GrouPN.ViewModels.Admin;

/// <summary>One line of the audit log as the page shows it.</summary>
/// <param name="Title">"Revoked laptop-02", or "Unlock refused" for a refused action.</param>
/// <param name="Detail">"Today 10:42 · signed by you@laptop-07 · done".</param>
/// <param name="IsRefused">Refused lines carry an icon besides their word.</param>
public sealed record AuditRow(string Title, string Detail, bool IsRefused)
{
    public string AccessibleName => $"{Title}. {Detail}";
}

/// <summary>The audit log's wording, kept apart from the page so each app can share it.</summary>
public static class AuditText
{
    /// <summary>
    /// Words an entry, with times in <paramref name="zone"/> relative to <paramref name="now"/>.
    /// </summary>
    public static AuditRow Row(AuditEntry entry, DateTimeOffset now, TimeZoneInfo zone)
    {
        var refused = entry.Outcome?.ResultCase == AuditOutcome.ResultOneofCase.Refused;
        var title = refused
            ? Names.Format(Strings.AuditRefused, Action(entry.Action, done: false))
            : Action(entry.Action, done: true);
        var parts = new List<string> { When(entry.At?.ToDateTimeOffset(), now, zone) };
        if (entry.Signer is { } signer)
        {
            var name = string.IsNullOrEmpty(signer.Comment) ? signer.Fingerprint : signer.Comment;
            parts.Add(Names.Format(Strings.AuditSignedBy, name));
        }
        if (refused && entry.Outcome is { } outcome)
        {
            parts.Add(Reason(outcome.Refused.Reason));
        }
        parts.Add(refused ? Strings.AuditOutcomeRefused : Strings.AuditOutcomeDone);
        return new AuditRow(title, string.Join(" · ", parts), refused);
    }

    /// <summary>"Today 10:42", "Yesterday 18:02", then the date and time.</summary>
    public static string When(DateTimeOffset? at, DateTimeOffset now, TimeZoneInfo zone)
    {
        if (at is not { } known)
        {
            return Strings.AuditTimeUnknown;
        }
        var local = TimeZoneInfo.ConvertTime(known, zone);
        var today = TimeZoneInfo.ConvertTime(now, zone).Date;
        var time = local.ToString("t", CultureInfo.CurrentCulture);
        if (local.Date == today)
        {
            return Names.Format(Strings.AuditToday, time);
        }
        if (local.Date == today.AddDays(-1))
        {
            return Names.Format(Strings.AuditYesterday, time);
        }
        return local.ToString("g", CultureInfo.CurrentCulture);
    }

    /// <summary>
    /// "Revoked laptop-02" when <paramref name="done"/>, else "Revoke laptop-02". A move names
    /// only the new address: the log does not keep the old one.
    /// </summary>
    public static string Action(AdminAction? action, bool done) =>
        action is null ? Strings.AuditUnknownAction : action.ActionCase switch
        {
            AdminAction.ActionOneofCase.Unlock =>
                done ? Strings.AuditUnlocked : Strings.AuditUnlock,
            AdminAction.ActionOneofCase.AddPeer => Names.Format(
                done ? Strings.AuditAdded : Strings.AuditAdd,
                action.AddPeer.Peer?.Name ?? "",
                HostText(action.AddPeer.Peer?.Host)),
            AdminAction.ActionOneofCase.RevokePeer => Names.Format(
                done ? Strings.AuditRevoked : Strings.AuditRevoke,
                action.RevokePeer.Name),
            AdminAction.ActionOneofCase.ReaddressPeer => Names.Format(
                done ? Strings.AuditMoved : Strings.AuditMove,
                action.ReaddressPeer.Name,
                HostText(action.ReaddressPeer.Host)),
            AdminAction.ActionOneofCase.ExportBundle => Names.Format(
                done ? Strings.AuditExported : Strings.AuditExport,
                action.ExportBundle.Name),
            AdminAction.ActionOneofCase.SetPeerServices => Names.Format(
                done ? Strings.AuditServicesChanged : Strings.AuditServicesChange,
                action.SetPeerServices.Name),
            AdminAction.ActionOneofCase.SetPeerNames => Names.Format(
                done ? Strings.AuditNamesChanged : Strings.AuditNamesChange,
                action.SetPeerNames.Name),
            AdminAction.ActionOneofCase.SetPhoneApp => Names.Format(
                done ? Strings.AuditAppSwitched : Strings.AuditAppSwitch,
                action.SetPhoneApp.Name,
                action.SetPhoneApp.GroupnApp ? Strings.AuditAppGroupn : Strings.AuditAppSingBox),
            AdminAction.ActionOneofCase.SetRealitySni => Names.Format(
                done ? Strings.AuditSniChanged : Strings.AuditSniChange,
                action.SetRealitySni.Sni),
            AdminAction.ActionOneofCase.SetCdn => action.SetCdn.Cdn is null
                ? (done ? Strings.AuditCdnRemoved : Strings.AuditCdnRemove)
                : (done ? Strings.AuditCdnChanged : Strings.AuditCdnChange),
            _ => Strings.AuditUnknownAction,
        };

    /// <summary>Why the server refused an action, in a few words.</summary>
    public static string Reason(ApiError? reason) =>
        reason?.CodeCase switch
        {
            ApiError.CodeOneofCase.KeyNotAdmin => Strings.AuditReasonKeyNotAdmin,
            ApiError.CodeOneofCase.SignatureInvalid => Strings.AuditReasonSignature,
            ApiError.CodeOneofCase.ChallengeExpired => Strings.AuditReasonExpired,
            ApiError.CodeOneofCase.ChallengeUsed => Strings.AuditReasonUsed,
            ApiError.CodeOneofCase.ChallengeUnknown => Strings.AuditReasonUnknownChallenge,
            ApiError.CodeOneofCase.NameTaken => Strings.AuditReasonNameTaken,
            ApiError.CodeOneofCase.AddressTaken => Strings.AuditReasonAddressTaken,
            ApiError.CodeOneofCase.PeerNotFound => Strings.AuditReasonPeerNotFound,
            ApiError.CodeOneofCase.PoolFull => Strings.AuditReasonPoolFull,
            ApiError.CodeOneofCase.Invalid => Strings.AuditReasonInvalid,
            ApiError.CodeOneofCase.ServerFailure => Strings.AuditReasonServerFailure,
            _ => Strings.AuditReasonOther,
        };

    private static string HostText(OverlayHost? host) => host is null ? "" : Names.For(host);
}

/// <summary>
/// Admin's audit log page: every admin change, who signed it, and the result, newest first.
/// The server shows it only within 15 minutes of this device's Unlock.
/// </summary>
public sealed partial class AuditLogViewModel(AdminSession session, TimeProvider clock)
    : ObservableObject
{
    /// <summary>The most lines the page asks for; the server's own default.</summary>
    public const uint Limit = 200;

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(IsEmpty))]
    public partial IReadOnlyList<AuditRow> Rows { get; private set; } = [];

    public bool IsEmpty => IsLoaded && Rows.Count == 0 && Error is null;

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(IsEmpty))]
    public partial bool IsLoaded { get; private set; }

    [ObservableProperty]
    public partial bool IsLoading { get; private set; }

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasError), nameof(IsEmpty))]
    public partial string? Error { get; private set; }

    public bool HasError => Error is not null;

    /// <summary>Another hub was selected: forgets the log of the one before.</summary>
    internal void Reset()
    {
        Rows = [];
        IsLoaded = false;
        Error = null;
    }

    [RelayCommand]
    public async Task LoadAsync()
    {
        IsLoading = true;
        try
        {
            var (log, error) = await session.ReadAuditLogAsync(Limit);
            Error = error;
            if (log is not null)
            {
                var now = clock.GetUtcNow();
                var zone = clock.LocalTimeZone;
                Rows = [.. log.Entries.Select(entry => AuditText.Row(entry, now, zone))];
                IsLoaded = true;
            }
        }
        finally
        {
            IsLoading = false;
        }
    }
}
