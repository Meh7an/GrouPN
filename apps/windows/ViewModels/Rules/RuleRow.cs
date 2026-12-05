using GrouPN.Agent.V1;

namespace GrouPN.ViewModels.Rules;

/// <summary>One rule on the Rules view, in the order the router decides.</summary>
/// <param name="Tag">The rule tag's word: "Always" or "Never".</param>
/// <param name="Detail">"And subdomains · overrides example.com".</param>
/// <param name="AccessibleName">The row as a screen reader says it, the list first.</param>
/// <param name="OptionsName">The row's menu button: "More options for example.com".</param>
/// <param name="MoveLabel">"Move to Never via VPN".</param>
/// <param name="RemoveLabel">"Remove example.com".</param>
public sealed record RuleRow(
    RoutingRule Rule,
    RuleList List,
    string Value,
    string Tag,
    string Detail,
    string AccessibleName,
    string OptionsName,
    string MoveLabel,
    string RemoveLabel)
{
    public bool IsAlways => List == RuleList.Always;

    public bool IsNever => List == RuleList.Never;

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
        return new RuleRow(
            rule,
            list,
            value,
            list == RuleList.Never ? Strings.RuleTagNever : Strings.RuleTagAlways,
            detail,
            string.Join(Strings.NameSeparator, RuleText.ListName(list), value, detail),
            Names.Format(Strings.RuleOptions, value),
            Names.Format(Strings.RuleMoveTo, RuleText.ListName(RuleText.Other(list))),
            Names.Format(Strings.RuleRemove, value));
    }
}
