using System.Globalization;
using GrouPN.Agent.V1;

namespace GrouPN.ViewModels;

/// <summary>Display names for the contract's values, and the wording of its errors.</summary>
public static class Names
{
    /// <summary>The profiles in the order every picker shows them.</summary>
    public static readonly IReadOnlyList<Profile> Profiles =
        [Profile.Lan, Profile.Internet, Profile.Full];

    /// <summary>The exit routes in the order every picker shows them.</summary>
    public static readonly IReadOnlyList<Exit> Exits = [Exit.Reality, Exit.Cdn];

    public static string For(Profile profile) =>
        profile switch
        {
            Profile.Lan => Strings.ProfileLan,
            Profile.Internet => Strings.ProfileInternet,
            Profile.Full => Strings.ProfileFull,
            _ => Strings.ProfileFull,
        };

    public static string For(Exit exit) =>
        exit == Exit.Cdn ? Strings.ExitCdn : Strings.ExitReality;

    /// <summary>The picker index of a profile, or -1 for none.</summary>
    public static int IndexOf(Profile? profile) =>
        profile is { } known ? Profiles.ToList().IndexOf(known) : -1;

    /// <summary>Words an error the agent answered with, as the design's errors read.</summary>
    public static string For(Error error) =>
        error.KindCase switch
        {
            Error.KindOneofCase.Agent => For(error.Agent),
            Error.KindOneofCase.Server => For(error.Server),
            Error.KindOneofCase.Invalid =>
                Format(Strings.ErrorRuleInvalid, ProblemWith(error.Invalid)),
            Error.KindOneofCase.Rule when error.Rule.AlreadyInList is { } taken => Format(
                Strings.RuleAlreadyInOther,
                Shown(taken.Rule ?? new RoutingRule()),
                Rules.RuleText.ListName(taken.List)),
            _ => ProductInfo.Fill(Strings.ErrorRefused),
        };

    /// <summary>
    /// What is wrong with a rule's value, short, as the import preview lists it: "not a valid
    /// address".
    /// </summary>
    public static string ProblemWith(ValidationError error) =>
        error.ProblemCase switch
        {
            ValidationError.ProblemOneofCase.Address => Strings.SkipAddress,
            ValidationError.ProblemOneofCase.HostBitsSet =>
                Format(Strings.SkipHostBits, error.HostBitsSet.Network),
            ValidationError.ProblemOneofCase.ZeroPrefix => Strings.SkipZeroPrefix,
            ValidationError.ProblemOneofCase.Domain => Strings.SkipDomain,
            ValidationError.ProblemOneofCase.RuleListHeader => Strings.SkipHeader,
            ValidationError.ProblemOneofCase.RuleOutsideList => Strings.SkipOutsideList,
            ValidationError.ProblemOneofCase.Ports => Strings.SkipPorts,
            ValidationError.ProblemOneofCase.AppId => Strings.SkipApp,
            ValidationError.ProblemOneofCase.AdapterId => Strings.SkipAdapter,
            ValidationError.ProblemOneofCase.AdapterLine => Strings.SkipAdapterLine,
            _ => Strings.SkipInvalid,
        };

    /// <summary>"10.66.0.22", or the host number when the agent left the address out.</summary>
    public static string For(OverlayHost host) =>
        string.IsNullOrEmpty(host.Address)
            ? host.Number.ToString(CultureInfo.CurrentCulture)
            : host.Address;

    private static string For(ApiError error) =>
        error.CodeCase switch
        {
            ApiError.CodeOneofCase.AddressTaken => Format(
                Strings.ErrorAddressTaken,
                For(error.AddressTaken.Host ?? new OverlayHost()),
                error.AddressTaken.By),
            ApiError.CodeOneofCase.PoolFull => Strings.ErrorPoolFull,
            ApiError.CodeOneofCase.AdminOnly => Strings.ErrorAdminOnly,
            ApiError.CodeOneofCase.NotAPeer => Strings.ErrorNotAPeer,
            ApiError.CodeOneofCase.Invalid =>
                Format(Strings.ErrorServerInvalid, error.Invalid.Message),
            ApiError.CodeOneofCase.NameTaken => Format(Strings.ErrorNameTaken, error.NameTaken.Name),
            ApiError.CodeOneofCase.PeerNotFound =>
                Format(Strings.ErrorPeerNotFound, error.PeerNotFound.Name),
            ApiError.CodeOneofCase.KeyNotAdmin => Strings.ErrorKeyNotAdmin,
            ApiError.CodeOneofCase.SignatureInvalid => Strings.ErrorSignatureInvalid,
            ApiError.CodeOneofCase.ChallengeExpired
                or ApiError.CodeOneofCase.ChallengeUsed
                or ApiError.CodeOneofCase.ChallengeUnknown => Strings.ErrorChallengeSpent,
            _ => ProductInfo.Fill(Strings.ErrorRefused),
        };

    private static string For(AgentError error) =>
        error.KindCase switch
        {
            AgentError.KindOneofCase.Busy => ProductInfo.Fill(Strings.ErrorBusy),
            // What the agent could not do, in its own sentence where it has one.
            AgentError.KindOneofCase.AgentFailure => error.AgentFailure.Detail.Length > 0
                ? error.AgentFailure.Detail
                : ProductInfo.Fill(Strings.ErrorAgentFailure),
            AgentError.KindOneofCase.NoProfile => Strings.ErrorNoProfile,
            AgentError.KindOneofCase.NotConnected => Strings.ErrorNotConnected,
            AgentError.KindOneofCase.LanUnavailable =>
                Format(Strings.ErrorLanUnavailable, For(error.LanUnavailable.Profile)),
            AgentError.KindOneofCase.ServerUnreachable => Strings.ErrorServerUnreachable,
            AgentError.KindOneofCase.ExitUnavailable =>
                Format(Strings.ErrorExitUnavailable, For(error.ExitUnavailable.Exit)),
            AgentError.KindOneofCase.BundleNotRecognized =>
                ProductInfo.Fill(Strings.ErrorNotABundle),
            AgentError.KindOneofCase.BundleForPhone =>
                Format(Strings.ErrorBundleForPhone, error.BundleForPhone.Name),
            AgentError.KindOneofCase.PortInUse => string.IsNullOrEmpty(error.PortInUse.By)
                ? Format(Strings.ErrorPortInUseUnknown, error.PortInUse.Port)
                : Format(Strings.ErrorPortInUse, error.PortInUse.Port, error.PortInUse.By),
            AgentError.KindOneofCase.RuleNotFound => Strings.ErrorRuleNotFound,
            AgentError.KindOneofCase.ServiceNotFound =>
                Format(Strings.ErrorServiceNotFound, error.ServiceNotFound.Peer),
            AgentError.KindOneofCase.ProfileNotFound => Strings.ErrorHubGone,
            // The Hubs page names both hubs of a conflict itself, from the status.
            AgentError.KindOneofCase.ProfileConflict
                when error.ProfileConflict.Detail.Length > 0 => error.ProfileConflict.Detail,
            _ => ProductInfo.Fill(Strings.ErrorRefused),
        };

    /// <summary>
    /// Says that <paramref name="peer"/> has a name, as its own or by hand.
    /// </summary>
    internal static string Used(string name, string peer) =>
        name == peer
            ? Format(Strings.ErrorNameIsPeer, name)
            : Format(Strings.ErrorNameUsed, name, peer);

    /// <summary>"home and office", "home, office and lab".</summary>
    internal static string Join(IReadOnlyList<string> names) =>
        names.Count < 2
            ? string.Concat(names)
            : Format(
                Strings.NamesPair,
                string.Join(Strings.NamesSeparator, names.Take(names.Count - 1)),
                names[^1]);

    /// <summary>A rule as an error names it: an application by its file name.</summary>
    private static string Shown(RoutingRule rule) =>
        Rules.RuleText.IsApp(rule)
            ? Rules.RuleRow.FileName(rule.App.Id)
            : Rules.RuleText.Value(rule);

    internal static string Format(string format, params object[] args) =>
        string.Format(CultureInfo.CurrentCulture, format, args);
}
