using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using GrouPN.Agent.V1;
using GrouPN.ViewModels.Agent;

namespace GrouPN.ViewModels.Network;

/// <summary>One adapter on the Network adapters page.</summary>
/// <param name="RuleIndex">The rule menu's choice, as AdaptersViewModel's indexes.</param>
/// <param name="RuleLine">"Preferred, 1st".</param>
/// <param name="StateLine">"In use: tunnel and direct traffic", "Skipped: Tailscale…".</param>
/// <param name="AccessibleName">The row as a screen reader says it.</param>
public sealed record AdapterRow(
    string Id,
    string Name,
    AdapterKind? Kind,
    bool IsPresent,
    bool IsInUse,
    int RuleIndex,
    string RuleLine,
    string StateLine,
    bool CanMoveUp,
    bool CanMoveDown,
    string AccessibleName)
{
    public bool IsPreferred => RuleIndex == AdaptersViewModel.PreferredIndex;

    /// <summary>The row's menu button: "Rule for Wi-Fi".</summary>
    public string MenuName => Names.Format(Strings.AdapterRuleFor, Name);
}

/// <summary>
/// The Network adapters page: the adapters in the order the agent tries them, each with its
/// rule, what it carries or why it is skipped, and the ones a rule names that are not here. A
/// rule changes from the row's menu; preferred adapters move up and down, written as priorities
/// 10, 20, 30. The page shows the agent's status as it comes, never a change ahead of it.
/// </summary>
public sealed partial class AdaptersViewModel : ObservableObject
{
    public const int AutomaticIndex = 0;

    public const int PreferredIndex = 1;

    public const int NeverIndex = 2;

    /// <summary>The step between preferred adapters' priorities.</summary>
    public const uint PriorityStep = 10;

    private readonly IAgentGateway _gateway;
    private IReadOnlyList<AdapterStatus> _adapters = [];

    public AdaptersViewModel(IAgentGateway gateway)
    {
        _gateway = gateway;
        Render(AdapterEnforcement.Unspecified);
    }

    /// <summary>A row moved: its id and where it is now, for focus and a screen reader.</summary>
    public event EventHandler<(string Id, string Text)>? Moved;

    public static string Intro => ProductInfo.Fill(Strings.AdaptersIntro);

    public static string EmptyBody => ProductInfo.Fill(Strings.AdaptersEmptyBody);

    [ObservableProperty]
    public partial IReadOnlyList<AdapterRow> Rows { get; private set; } = [];

    /// <summary>How far the rules apply on this device.</summary>
    [ObservableProperty]
    public partial string EnforcementNote { get; private set; } = "";

    /// <summary>The rules are saved only: the note shows as a warning.</summary>
    [ObservableProperty]
    public partial bool IsNotApplied { get; private set; }

    /// <summary>The agent lists no adapter: "No adapters found".</summary>
    [ObservableProperty]
    public partial bool IsEmpty { get; private set; }

    [ObservableProperty]
    public partial bool HasRows { get; private set; }

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(CanEdit))]
    public partial bool IsBusy { get; private set; }

    public bool CanEdit => !IsBusy;

    /// <summary>Why the last change failed; null after one that worked.</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasError))]
    public partial string? Error { get; private set; }

    public bool HasError => Error is not null;

    /// <summary>Takes a status from the agent's stream.</summary>
    public void Apply(AgentStatus status)
    {
        _adapters = [.. status.Adapters];
        Render(status.AdapterEnforcement);
    }

    /// <summary>The row's menu picked a rule; picking the one it has changes nothing.</summary>
    public Task SetRuleAsync(AdapterRow row, int index)
    {
        if (row.RuleIndex == index || IsBusy)
        {
            return Task.CompletedTask;
        }
        return index switch
        {
            AutomaticIndex => ChangeAsync([(row.Id, null)]),
            NeverIndex => ChangeAsync([(row.Id, Never())]),
            PreferredIndex => ChangeAsync([(row.Id, Prefer(NextPriority()))]),
            _ => Task.CompletedTask,
        };
    }

    [RelayCommand]
    private Task MoveUpAsync(AdapterRow? row) => MoveAsync(row, -1);

    [RelayCommand]
    private Task MoveDownAsync(AdapterRow? row) => MoveAsync(row, 1);

    /// <summary>
    /// Swaps a preferred adapter with its preferred neighbour, then writes 10, 20, 30 for every
    /// preferred adapter whose priority changes: one or two calls once they are numbered so.
    /// </summary>
    private async Task MoveAsync(AdapterRow? row, int step)
    {
        if (row is null || IsBusy)
        {
            return;
        }
        var order = Preferred().Select(adapter => adapter.Id).ToList();
        var at = order.IndexOf(row.Id);
        var to = at + step;
        if (at < 0 || to < 0 || to >= order.Count)
        {
            return;
        }
        (order[at], order[to]) = (order[to], order[at]);
        var current = Preferred()
            .ToDictionary(adapter => adapter.Id, adapter => adapter.Rule.Priority);
        var writes = order
            .Select((id, index) => (Id: id, Priority: (uint)(index + 1) * PriorityStep))
            .Where(entry => current[entry.Id] != entry.Priority)
            .Select(entry => (entry.Id, (AdapterRule?)Prefer(entry.Priority)))
            .ToList();
        if (await ChangeAsync(writes))
        {
            Moved?.Invoke(this, (row.Id, Names.Format(
                Strings.AdapterMoved,
                row.Name,
                AdapterText.RuleLine(AdapterRuleKind.Prefer, to + 1))));
        }
    }

    /// <summary>
    /// Sends the changes in order, stopping at the first refusal; null clears a rule. The rows
    /// follow the agent's next status, so a change that stopped halfway shows as it stands.
    /// </summary>
    private async Task<bool> ChangeAsync(IReadOnlyList<(string Id, AdapterRule? Rule)> changes)
    {
        IsBusy = true;
        Error = null;
        try
        {
            foreach (var (id, rule) in changes)
            {
                var error = rule is null
                    ? (await _gateway.ClearAdapterRuleAsync(id, CancellationToken.None)).Error
                    : (await _gateway.SetAdapterRuleAsync(id, rule, CancellationToken.None)).Error;
                if (error is not null)
                {
                    Error = Names.For(error);
                    return false;
                }
            }
            return true;
        }
        catch (AgentException)
        {
            Error = ProductInfo.Fill(Strings.ErrorUnavailable);
            return false;
        }
        finally
        {
            IsBusy = false;
        }
    }

    /// <summary>A priority after every preferred adapter's, so a new one goes last.</summary>
    private uint NextPriority()
    {
        var highest = Preferred()
            .Select(adapter => adapter.Rule.Priority)
            .DefaultIfEmpty(0u)
            .Max();
        return Math.Min(highest + PriorityStep, ushort.MaxValue);
    }

    private IEnumerable<AdapterStatus> Preferred() =>
        _adapters.Where(adapter => AdapterText.KindOf(adapter) == AdapterRuleKind.Prefer);

    private static AdapterRule Prefer(uint priority) =>
        new() { Kind = AdapterRuleKind.Prefer, Priority = priority };

    private static AdapterRule Never() => new() { Kind = AdapterRuleKind.Never };

    private void Render(AdapterEnforcement enforcement)
    {
        var preferred = Preferred().Select(adapter => adapter.Id).ToList();
        List<AdapterRow> rows = [.. _adapters.Select(adapter =>
        {
            var kind = AdapterText.KindOf(adapter);
            var place = preferred.IndexOf(adapter.Id);
            var name = AdapterText.NameOf(adapter);
            var rule = AdapterText.RuleLine(kind, place + 1);
            var state = AdapterText.StateLine(adapter);
            return new AdapterRow(
                adapter.Id,
                name,
                adapter.HasKind ? adapter.Kind : null,
                adapter.Present,
                adapter.CarriesTunnel || adapter.CarriesDirect,
                kind switch
                {
                    AdapterRuleKind.Prefer => PreferredIndex,
                    AdapterRuleKind.Never => NeverIndex,
                    _ => AutomaticIndex,
                },
                rule,
                state,
                place > 0,
                place >= 0 && place < preferred.Count - 1,
                string.Join(Strings.NameSeparator, name, rule, state));
        })];
        // Every status brings the adapters again; an unchanged list keeps its rows, so an open
        // menu and the focus in it stay.
        if (!rows.SequenceEqual(Rows))
        {
            Rows = rows;
        }
        EnforcementNote = AdapterText.PageEnforcement(enforcement);
        IsNotApplied =
            enforcement is not (AdapterEnforcement.Exact or AdapterEnforcement.BestEffort);
        IsEmpty = Rows.Count == 0;
        HasRows = Rows.Count > 0;
    }
}
