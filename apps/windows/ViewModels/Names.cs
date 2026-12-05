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
            _ => ProductInfo.Fill(Strings.ErrorRefused),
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
            AgentError.KindOneofCase.AgentFailure => ProductInfo.Fill(Strings.ErrorAgentFailure),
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
            _ =>ProductInfo.Fill(Strings.ErrorRefused),
        };

    internal static string Format(string format, params object[] args) =>
        string.Format(CultureInfo.CurrentCulture, format, args);
}
