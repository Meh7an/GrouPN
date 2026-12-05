using CommunityToolkit.Mvvm.ComponentModel;
using GrouPN.Agent.V1;

namespace GrouPN.ViewModels.Rules;

/// <summary>
/// The Add rule and Edit rule dialogs (design/screens/ScreenRules.dc.html): the value, how a
/// domain matches, and the list. The value is checked as the agent checks it, and a rule that
/// either list holds already is refused with where it is. The value says what is wrong only
/// once it was typed in.
/// </summary>
public sealed partial class RuleEditor : ObservableObject
{
    /// <summary>The Match choices, as indexes.</summary>
    public const int SubdomainsIndex = 0;

    public const int ExactIndex = 1;

    /// <summary>The list choices, as indexes.</summary>
    public const int AlwaysIndex = 0;

    public const int NeverIndex = 1;

    private readonly RuleRow? _editing;
    private readonly IReadOnlyList<(RoutingRule Rule, RuleList List)> _others;
    private bool _typed;

    internal RuleEditor(
        RuleRow? editing,
        RuleList startList,
        IReadOnlyList<(RoutingRule Rule, RuleList List)> others)
    {
        _editing = editing;
        _others = others;
        if (editing is { } row)
        {
            Value = row.Value;
            MatchIndex = RuleText.Match(row.Rule) == DomainMatch.Exact
                ? ExactIndex
                : SubdomainsIndex;
            startList = row.List;
            _typed = true;
        }
        ListIndex = startList == RuleList.Never ? NeverIndex : AlwaysIndex;
        Check();
    }

    public bool IsNew => _editing is null;

    public RuleRow? Editing => _editing;

    public string Title =>
        _editing is { } row ? Names.Format(Strings.EditRuleTitle, row.Value) : Strings.AddRule;

    public string SaveLabel => IsNew ? Strings.AddRule : Strings.Save;

    public IReadOnlyList<string> MatchNames { get; } =
        [Strings.RuleMatchSubdomains, Strings.RuleMatchExact];

    public IReadOnlyList<string> ListNames { get; } =
        [ProductInfo.Fill(Strings.RuleAddToAlways), Strings.RuleAddToNever];

    [ObservableProperty]
    public partial string Value { get; set; } = "";

    [ObservableProperty]
    public partial int MatchIndex { get; set; } = SubdomainsIndex;

    [ObservableProperty]
    public partial int ListIndex { get; set; } = AlwaysIndex;

    /// <summary>The Match choice shows only for a domain; addresses ignore it.</summary>
    [ObservableProperty]
    public partial bool IsMatchShown { get; private set; } = true;

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasValueError))]
    public partial string? ValueError { get; private set; }

    public bool HasValueError => ValueError is not null;

    /// <summary>Why the agent refused the last save; null before one.</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasSaveError))]
    public partial string? SaveError { get; internal set; }

    public bool HasSaveError => SaveError is not null;

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(CanSave))]
    public partial bool IsSaving { get; internal set; }

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(CanSave))]
    public partial bool IsValid { get; private set; }

    public bool CanSave => IsValid && !IsSaving;

    public RuleList List => ListIndex == NeverIndex ? RuleList.Never : RuleList.Always;

    public DomainMatch Match =>
        MatchIndex == ExactIndex ? DomainMatch.Exact : DomainMatch.WithSubdomains;

    partial void OnValueChanged(string value)
    {
        _typed = true;
        Check();
    }

    partial void OnMatchIndexChanged(int value) => Check();

    partial void OnListIndexChanged(int value) => Check();

    /// <summary>The value to send, trimmed; null while the form is not valid.</summary>
    internal string? Build() => IsValid ? Value.Trim() : null;

    private void Check()
    {
        IsMatchShown = !RuleText.LooksLikeAddress(Value);
        var parsed = RuleText.Parse(Value, Match);
        var error = parsed.Rule is { } rule ? Conflict(rule) : parsed.Error;
        ValueError = _typed ? error : null;
        IsValid = error is null;
    }

    private string? Conflict(RoutingRule rule)
    {
        foreach (var (other, list) in _others)
        {
            if (!other.Equals(rule))
            {
                continue;
            }
            var value = RuleText.Value(rule);
            return list == List
                ? Names.Format(Strings.RuleAlreadyInSame, value, RuleText.ListName(list))
                : Names.Format(Strings.RuleAlreadyInOther, value, RuleText.ListName(list));
        }
        return null;
    }
}
