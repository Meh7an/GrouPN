using GrouPN.Agent.V1;

namespace GrouPN.ViewModels.Lan;

/// <summary>
/// The wording of a service's access level. A level is never named by a profile's name alone,
/// which already means something else on Status.
/// </summary>
public static class LevelText
{
    /// <summary>The level menu's choices, as indexes; the first clears this device's own.</summary>
    public const int DefaultIndex = 0;

    public const int LanIndex = 1;

    public const int InternetIndex = 2;

    public const int FullIndex = 3;

    /// <summary>The add and edit dialogs' choices, as indexes: LAN, Internet, Full.</summary>
    public static IReadOnlyList<AccessLevel> Levels { get; } =
        [AccessLevel.Lan, AccessLevel.Internet, AccessLevel.Full];

    /// <summary>A level's place in <see cref="Levels"/>.</summary>
    public static int DialogIndex(AccessLevel level) =>
        Known(level) switch
        {
            AccessLevel.Internet => 1,
            AccessLevel.Full => 2,
            _ => 0,
        };

    /// <summary>Unspecified reads as LAN, as the contract says.</summary>
    public static AccessLevel Known(AccessLevel level) =>
        level is AccessLevel.Internet or AccessLevel.Full ? level : AccessLevel.Lan;

    /// <summary>"Follows the profile", as a menu choice.</summary>
    public static string Choice(AccessLevel level) =>
        Known(level) switch
        {
            AccessLevel.Internet => Strings.LevelInternet,
            AccessLevel.Full => ProductInfo.Fill(Strings.LevelFull),
            _ => Strings.LevelLan,
        };

    /// <summary>The announcing device's choice: "Follows their profile", for its own dialog.</summary>
    public static string PeerChoice(AccessLevel level) =>
        Known(level) switch
        {
            AccessLevel.Internet => Strings.LevelPeerInternet,
            AccessLevel.Full => ProductInfo.Fill(Strings.LevelPeerFull),
            _ => Strings.LevelPeerLan,
        };

    /// <summary>
    /// "Access: follows the profile", with "· set by you" for an override, or the hub it counts
    /// for where there are several: <paramref name="hub"/> is the selected one then.
    /// </summary>
    public static string AccessLine(ServiceEntry entry, string? hub)
    {
        var line = Names.Format(Strings.AccessLine, Word(entry.EffectiveLevel));
        return !entry.HasLocalLevel ? line
            : hub is not null && entry.LocalLevelForProfile
                ? Names.Format(Strings.AccessOnlyWhileSelected, line, hub)
                : Names.Format(Strings.AccessLineSetByYou, line);
    }

    /// <summary>The level mid-sentence: "follows the profile".</summary>
    public static string Word(AccessLevel level) =>
        Known(level) switch
        {
            AccessLevel.Internet => Strings.LevelWordInternet,
            AccessLevel.Full => ProductInfo.Fill(Strings.LevelWordFull),
            _ => Strings.LevelWordLan,
        };

    /// <summary>The level menu's first choice: "desk-01's choice: follows the profile".</summary>
    public static string DefaultChoice(ServiceEntry entry) =>
        Names.Format(Strings.LevelDefaultChoice, entry.Peer, Word(entry.AnnouncedLevel));

    /// <summary>The menu's checked choice: the default unless this device set its own.</summary>
    public static int IndexOf(ServiceEntry entry) =>
        !entry.HasLocalLevel ? DefaultIndex
            : Known(entry.LocalLevel) switch
            {
                AccessLevel.Internet => InternetIndex,
                AccessLevel.Full => FullIndex,
                _ => LanIndex,
            };

    /// <summary>The level a menu choice sets; null clears this device's own.</summary>
    public static AccessLevel? LevelAt(int index) =>
        index switch
        {
            LanIndex => AccessLevel.Lan,
            InternetIndex => AccessLevel.Internet,
            FullIndex => AccessLevel.Full,
            _ => null,
        };

    /// <summary>
    /// Whether a service at <paramref name="level"/> is reachable now: in the Internet profile
    /// from Internet up, while off only at Full.
    /// </summary>
    public static bool Reaches(AccessLevel level, bool off) =>
        off ? Known(level) == AccessLevel.Full : Known(level) != AccessLevel.Lan;
}
