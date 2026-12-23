using System.Net;
using GrouPN.Agent.V1;
using State = GrouPN.Agent.V1.ConnectionState.StateOneofCase;

namespace GrouPN.ViewModels.Hubs;

/// <summary>How far a hub is, as its row says it.</summary>
public enum HubState
{
    Off,
    Connecting,
    Connected,
    Reconnecting,
    Unreachable,
}

/// <summary>What the hub a rule names does for the rule now.</summary>
public enum RuleHubKind
{
    /// <summary>The rule goes through the hub.</summary>
    Through,
    /// <summary>The hub is off and still carries the rule, without joining its LAN.</summary>
    OffButUsed,
    /// <summary>The hub can't be reached, so the rule is skipped.</summary>
    Skipped,
    /// <summary>The hub is no longer on this device, so the rule does nothing.</summary>
    Removed,
}

/// <param name="Name">The hub's name; empty for a removed one.</param>
public readonly record struct RuleHub(RuleHubKind Kind, string Name);

/// <summary>
/// What the views say and ask about hubs. The agent lists the selected hub first; every list of
/// hubs here goes by slot, so a hub keeps its place when another one is selected.
/// </summary>
public static class HubText
{
    /// <summary>How long a hub's name may be, as one DNS label.</summary>
    public const int MaxNameLength = 63;

    public static HubState StateOf(ProfileStatus hub) =>
        hub.Connection?.StateCase switch
        {
            State.Connecting => HubState.Connecting,
            State.Connected => HubState.Connected,
            State.Reconnecting => HubState.Reconnecting,
            State.Down => HubState.Unreachable,
            _ => HubState.Off,
        };

    /// <summary>"Connected", "Can't be reached", as a row starts.</summary>
    public static string Word(HubState state) =>
        state switch
        {
            HubState.Connecting => Strings.HubConnecting,
            HubState.Connected => Strings.HubConnected,
            HubState.Reconnecting => Strings.HubReconnecting,
            HubState.Unreachable => Strings.HubCantBeReached,
            _ => Strings.HubOff,
        };

    /// <summary>What a screen reader hears when a hub gets to a state: "office is off".</summary>
    public static string Announcement(HubState state, string hub) =>
        Names.Format(
            state switch
            {
                HubState.Connecting => Strings.HubNowConnecting,
                HubState.Connected => Strings.HubNowConnected,
                HubState.Reconnecting => Strings.HubNowReconnecting,
                HubState.Unreachable => Strings.HubUnreachable,
                _ => Strings.HubNowOff,
            },
            hub);

    public static IReadOnlyList<ProfileStatus> InOrder(IEnumerable<ProfileStatus> hubs) =>
        [.. hubs.OrderBy(hub => hub.Slot)];

    public static int ConnectedCount(IEnumerable<ProfileStatus> hubs) =>
        hubs.Count(hub => StateOf(hub) == HubState.Connected);

    /// <summary>The selected hub where there are several to name; null with one.</summary>
    public static ProfileStatus? SelectedOfSeveral(IReadOnlyCollection<ProfileStatus> hubs) =>
        hubs.Count > 1 ? hubs.FirstOrDefault(hub => hub.Selected) : null;

    /// <summary>What the hub <paramref name="via"/> does for a rule that names it.</summary>
    public static RuleHub RuleHubOf(IEnumerable<ProfileStatus> hubs, string via)
    {
        if (hubs.FirstOrDefault(hub => hub.Id == via) is not { } hub)
        {
            return new RuleHub(RuleHubKind.Removed, "");
        }
        var state = StateOf(hub);
        var exitIsDown = hub.HasExitUp && !hub.ExitUp;
        var kind = state switch
        {
            HubState.Connecting => RuleHubKind.Through,
            HubState.Unreachable => RuleHubKind.Skipped,
            _ when exitIsDown => RuleHubKind.Skipped,
            HubState.Off => RuleHubKind.OffButUsed,
            _ => RuleHubKind.Through,
        };
        return new RuleHub(kind, hub.Name);
    }

    /// <summary>Whether two hubs' networks, such as "10.66.0.0/24", share addresses.</summary>
    public static bool Overlap(string first, string second) =>
        IPNetwork.TryParse(first, out var a)
        && IPNetwork.TryParse(second, out var b)
        && (a.Contains(b.BaseAddress) || b.Contains(a.BaseAddress));

    /// <summary>
    /// What is wrong with a hub's name, with a name that would do where one can be made from it;
    /// null for a name the agent takes. Letters may be typed in either case.
    /// </summary>
    public static string? NameProblem(string input)
    {
        var name = input.Trim();
        if (name.Length == 0)
        {
            return Strings.HubNameEmpty;
        }
        if (IsName(name))
        {
            return null;
        }
        var problem = name.Any(char.IsWhiteSpace) ? Strings.HubNameSpaces
            : !name.All(c => char.IsAsciiLetterOrDigit(c) || c == '-') ? Strings.HubNameLetters
            : name.Length > MaxNameLength ? Names.Format(Strings.HubNameTooLong, MaxNameLength)
            : Strings.HubNameHyphen;
        return Suggestion(name) is { } suggestion
            ? Names.Format(Strings.HubNameTry, problem, suggestion)
            : problem;
    }

    private static bool IsName(string name) =>
        name.Length is > 0 and <= MaxNameLength
        && name.All(c => char.IsAsciiLetterOrDigit(c) || c == '-')
        && name[0] != '-'
        && name[^1] != '-';

    /// <summary>The name with every run of other characters as one hyphen.</summary>
    private static string? Suggestion(string name)
    {
        var letters = name.Select(c => char.IsAsciiLetterOrDigit(c) ? char.ToLowerInvariant(c) : ' ');
        var words = string.Concat(letters).Split(' ', StringSplitOptions.RemoveEmptyEntries);
        var joined = string.Join('-', words);
        var made = joined[..Math.Min(joined.Length, MaxNameLength)].TrimEnd('-');
        return IsName(made) ? made : null;
    }
}
