using GrouPN.Agent.V1;
using GrouPN.ViewModels.Hubs;

namespace GrouPN.ViewModels.Rules;

/// <summary>What an always rule's row says of the hub the rule goes through.</summary>
/// <param name="Through">"selected hub" or "through office"; null says nothing.</param>
/// <param name="Problem">"Skipped: office can't be reached"; null when the hub is there.</param>
/// <param name="IsWarning">The rule is skipped now: the problem shows as a warning.</param>
/// <param name="IsInactive">The hub was removed, so the rule does nothing.</param>
public readonly record struct RowHub(
    string? Through,
    string? Problem = null,
    bool IsWarning = false,
    bool IsInactive = false)
{
    /// <summary>
    /// The words for a rule in <paramref name="list"/> that names <paramref name="via"/>. With
    /// one hub a row says nothing, unless the rule names another that was removed.
    /// </summary>
    internal static RowHub Of(IReadOnlyList<ProfileStatus> hubs, RuleList list, string? via)
    {
        if (hubs.Count == 0 || list == RuleList.Never)
        {
            return default;
        }
        if (via is null)
        {
            return hubs.Count > 1 ? new RowHub(Strings.RuleSelectedHub) : default;
        }
        var hub = HubText.RuleHubOf(hubs, via);
        if (hub.Kind == RuleHubKind.Removed)
        {
            return new RowHub(null, Strings.RuleHubRemoved, IsInactive: true);
        }
        if (hubs.Count < 2)
        {
            return default;
        }
        var through = Names.Format(Strings.RuleThroughHub, hub.Name);
        return hub.Kind switch
        {
            RuleHubKind.OffButUsed =>
                new RowHub(through, Names.Format(Strings.RuleHubOff, hub.Name)),
            RuleHubKind.Skipped => new RowHub(
                through,
                Names.Format(Strings.RuleHubSkipped, hub.Name),
                IsWarning: true),
            _ => new RowHub(through),
        };
    }
}

/// <summary>One rule on the Rules view, in the order the router decides.</summary>
/// <param name="Value">The rule as the agent takes it: "example.com", "app:C:\…\firefox.exe".</param>
/// <param name="Display">What the row shows: the value, or an application's name.</param>
/// <param name="Tag">The rule tag's word: "Always" or "Never".</param>
/// <param name="Detail">
/// "And subdomains · overrides example.com · through office", the hub only where there are
/// several.
/// </param>
/// <param name="AccessibleName">The row as a screen reader says it, the list first.</param>
/// <param name="OptionsName">The row's menu button: "More options for example.com".</param>
/// <param name="MoveLabel">"Move to Never via VPN".</param>
/// <param name="RemoveLabel">"Remove example.com".</param>
/// <param name="AppPath">An application rule's executable, for its icon; null otherwise.</param>
/// <param name="IsAppFound">Whether an application rule's executable is on this device.</param>
/// <param name="Hub">What the row says of the hub an always rule goes through.</param>
/// <param name="Prefers">"Prefers Wi-Fi", for an app with adapters of its own.</param>
/// <param name="CanHaveAdapters">Whether the row's menu leads to the app's own adapters.</param>
public sealed record RuleRow(
    RoutingRule Rule,
    RuleList List,
    string Value,
    string Display,
    string Tag,
    string Detail,
    string AccessibleName,
    string OptionsName,
    string MoveLabel,
    string RemoveLabel,
    string? AppPath = null,
    bool IsAppFound = false,
    RowHub Hub = default,
    string? Prefers = null,
    bool CanHaveAdapters = false)
{
    public bool HasPrefers => Prefers is not null;

    public bool IsAlways => List == RuleList.Always;

    public bool IsNever => List == RuleList.Never;

    public bool IsApp => AppPath is not null;

    /// <summary>The rule's hub was removed, so the rule does nothing: its tag shows faint.</summary>
    public bool IsInactive => Hub.IsInactive;

    /// <summary>The line under a rule whose hub does not simply carry it.</summary>
    public string? Problem => Hub.Problem;

    public bool HasProblemWarning => Hub is { Problem: not null, IsWarning: true };

    public bool HasProblemNote => Hub is { Problem: not null, IsWarning: false };

    /// <summary>An application rule is not edited as text: it is added again from the picker.</summary>
    public bool CanEditValue => !IsApp;

    /// <summary>
    /// The row for <paramref name="rule"/>; <paramref name="overrides"/> is the rule of the other
    /// list it wins over, if any.
    /// </summary>
    public static RuleRow From(
        RoutingRule rule,
        RuleList list,
        RoutingRule? overrides,
        RowHub hub = default)
    {
        var value = RuleText.Value(rule);
        var detail = JoinLine(
            RuleText.Kind(rule),
            overrides is null
                ? null
                : Names.Format(Strings.RuleOverrides, RuleText.Value(overrides)),
            hub.Through);
        return Build(rule, list, value, value, detail, null, false, hub);
    }

    /// <summary>
    /// The row for an application rule: its name from <paramref name="found"/>, or the file name
    /// when the executable is not on this device; <paramref name="unenforceable"/> marks a rule
    /// this device's agent can never apply. <paramref name="prefers"/> names the app's own
    /// adapters, if it has some.
    /// </summary>
    public static RuleRow ForApp(
        RoutingRule rule,
        RuleList list,
        AppCandidate? found,
        bool unenforceable,
        RowHub hub = default,
        string? prefers = null,
        bool canHaveAdapters = false)
    {
        var path = rule.App.Id;
        var display = found?.Name ?? FileName(path);
        var where = found is null ? Strings.AppNotFound : path;
        var detail = JoinLine(
            Names.Format(Strings.AppRuleLine, where),
            hub.Through,
            unenforceable ? Strings.AppNotEnforceable : null);
        return Build(
            rule,
            list,
            RuleText.Value(rule),
            display,
            detail,
            path,
            found is not null,
            hub,
            prefers) with
        {
            CanHaveAdapters = canHaveAdapters,
        };
    }

    private static string JoinLine(params string?[] parts) =>
        string.Join(Strings.LineSeparator, parts.Where(part => part is not null));

    /// <summary>The last part of a path, with "/" or "\" between parts.</summary>
    public static string FileName(string path)
    {
        var cut = path.LastIndexOfAny(['\\', '/']);
        return cut >= 0 && cut < path.Length - 1 ? path[(cut + 1)..] : path;
    }

    private static RuleRow Build(
        RoutingRule rule,
        RuleList list,
        string value,
        string display,
        string detail,
        string? appPath,
        bool found,
        RowHub hub,
        string? prefers = null) =>
        new(
            rule,
            list,
            value,
            display,
            list == RuleList.Never ? Strings.RuleTagNever : Strings.RuleTagAlways,
            detail,
            string.Join(
                Strings.NameSeparator,
                new[] { RuleText.ListName(list), display, detail, prefers, hub.Problem }
                    .Where(part => part is not null)),
            Names.Format(Strings.RuleOptions, display),
            Names.Format(Strings.RuleMoveTo, RuleText.ListName(RuleText.Other(list))),
            Names.Format(Strings.RuleRemove, display),
            appPath,
            found,
            hub,
            prefers);
}
