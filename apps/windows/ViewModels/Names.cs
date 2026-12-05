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
        error.KindCase == Error.KindOneofCase.Agent
            ? For(error.Agent)
            : ProductInfo.Fill(Strings.ErrorRefused);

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
