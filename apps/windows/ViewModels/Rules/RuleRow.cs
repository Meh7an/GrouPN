using GrouPN.Agent.V1;

namespace GrouPN.ViewModels.Rules;

/// <summary>One rule on the Rules view, in the order the router decides.</summary>
/// <param name="Value">The rule as the agent takes it: "example.com", "app:C:\…\firefox.exe".</param>
/// <param name="Display">What the row shows: the value, or an application's name.</param>
/// <param name="Tag">The rule tag's word: "Always" or "Never".</param>
/// <param name="Detail">"And subdomains · overrides example.com".</param>
/// <param name="AccessibleName">The row as a screen reader says it, the list first.</param>
/// <param name="OptionsName">The row's menu button: "More options for example.com".</param>
/// <param name="MoveLabel">"Move to Never via VPN".</param>
/// <param name="RemoveLabel">"Remove example.com".</param>
/// <param name="AppPath">An application rule's executable, for its icon; null otherwise.</param>
/// <param name="IsAppFound">Whether an application rule's executable is on this device.</param>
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
    bool IsAppFound = false)
{
    public bool IsAlways => List == RuleList.Always;

    public bool IsNever => List == RuleList.Never;

    public bool IsApp => AppPath is not null;

    /// <summary>An application rule is not edited as text: it is added again from the picker.</summary>
    public bool CanEditValue => !IsApp;

    /// <summary>
    /// The row for <paramref name="rule"/>; <paramref name="overrides"/> is the rule of the other
    /// list it wins over, if any.
    /// </summary>
    public static RuleRow From(RoutingRule rule, RuleList list, RoutingRule? overrides)
    {
        var value = RuleText.Value(rule);
        var detail = overrides is null
            ? RuleText.Kind(rule)
            : string.Join(
                Strings.LineSeparator,
                RuleText.Kind(rule),
                Names.Format(Strings.RuleOverrides, RuleText.Value(overrides)));
        return Build(rule, list, value, value, detail, null, false);
    }

    /// <summary>
    /// The row for an application rule: its name from <paramref name="found"/>, or the file name
    /// when the executable is not on this device; <paramref name="unenforceable"/> marks a rule
    /// this device's agent can never apply.
    /// </summary>
    public static RuleRow ForApp(
        RoutingRule rule,
        RuleList list,
        AppCandidate? found,
        bool unenforceable)
    {
        var path = rule.App.Id;
        var display = found?.Name ?? FileName(path);
        var where = found is null ? Strings.AppNotFound : path;
        var detail = Names.Format(Strings.AppRuleLine, where);
        if (unenforceable)
        {
            detail = string.Join(Strings.LineSeparator, detail, Strings.AppNotEnforceable);
        }
        return Build(rule, list, RuleText.Value(rule), display, detail, path, found is not null);
    }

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
        bool found) =>
        new(
            rule,
            list,
            value,
            display,
            list == RuleList.Never ? Strings.RuleTagNever : Strings.RuleTagAlways,
            detail,
            string.Join(Strings.NameSeparator, RuleText.ListName(list), display, detail),
            Names.Format(Strings.RuleOptions, display),
            Names.Format(Strings.RuleMoveTo, RuleText.ListName(RuleText.Other(list))),
            Names.Format(Strings.RuleRemove, display),
            appPath,
            found);
}
