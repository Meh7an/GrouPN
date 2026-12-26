using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using GrouPN.Agent.V1;
using GrouPN.ViewModels.Agent;
using GrouPN.ViewModels.Hubs;

namespace GrouPN.ViewModels.Rules;

/// <summary>Which rules the Rules view lists.</summary>
public enum RuleFilter
{
    All,
    Always,
    Never,
    Apps,
}

/// <summary>
/// The Rules view (design/screens/ScreenRules.dc.html): both lists as one, most specific first,
/// with Always and Never tags, a filter, add, edit, move, remove, and import and export of a
/// rules file. The agent applies the rules in every state, so the view works while off and
/// down too; a line on top says what the rules do now. After each change the view reads the
/// lists again, so it always shows them as the agent keeps them.
/// </summary>
public sealed partial class RulesViewModel : ObservableObject
{
    private readonly IAgentGateway _gateway;
    private readonly IFilePicker _picker;
    private readonly IFileSaver _saver;
    private readonly IAppCatalog _apps;
    private RuleLists _saved = new();
    // The lists above hold each rule without its hub, so a rule compares equal however it goes;
    // the hubs of the rules that name one are here.
    private Dictionary<RoutingRule, string> _via = [];
    private IReadOnlyList<ProfileStatus> _hubs = [];
    private AppRuleStatus _appStatus = new();
    // The apps with adapters of their own, each with "Prefers Wi-Fi".
    private IReadOnlyList<(string App, string Prefers)> _preferences = [];
    private bool _knowsAppAdapters;

    public RulesViewModel(
        IAgentGateway gateway,
        IFilePicker picker,
        IFileSaver saver,
        IAppCatalog? apps = null)
    {
        _gateway = gateway;
        _picker = picker;
        _saver = saver;
        _apps = apps ?? new NoApps();
        Render();
    }

    /// <summary>This device's applications, which their own adapters are picked from too.</summary>
    internal IAppCatalog Apps => _apps;

    /// <summary>"Apps · 2".</summary>
    [ObservableProperty]
    public partial string AppsLabel { get; private set; } = "";

    /// <summary>
    /// The note above the list while an app rule exists and this device does not apply app rules
    /// exactly: best-effort, or saved only.
    /// </summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasAppsNote))]
    public partial string? AppsNote { get; private set; }

    public bool HasAppsNote => AppsNote is not null;

    /// <summary>The note says app rules are not applied at all: it shows as a warning.</summary>
    [ObservableProperty]
    public partial bool IsAppsNoteWarning { get; private set; }

    [ObservableProperty]
    public partial IReadOnlyList<RuleRow> Rows { get; private set; } = [];

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(FilterIndex))]
    public partial RuleFilter Filter { get; set; } = RuleFilter.All;

    /// <summary>The filter picker's index, in <see cref="RuleFilter"/> order.</summary>
    public int FilterIndex
    {
        get => (int)Filter;
        set => Filter = Enum.IsDefined((RuleFilter)value) ? (RuleFilter)value : RuleFilter.All;
    }

    /// <summary>The filter's labels: "All · 5", "Always · 3", "Never · 2".</summary>
    [ObservableProperty]
    public partial string AllLabel { get; private set; } = "";

    [ObservableProperty]
    public partial string AlwaysLabel { get; private set; } = "";

    [ObservableProperty]
    public partial string NeverLabel { get; private set; } = "";

    /// <summary>What the rules do in the current state, as the line on top says it.</summary>
    [ObservableProperty]
    public partial string StateLine { get; private set; } = "";

    /// <summary>The VPN is down, so always rules go direct: the line shows as a warning.</summary>
    [ObservableProperty]
    public partial bool IsBypassed { get; private set; }

    /// <summary>Whether lists were read since the app started.</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(CanEdit), nameof(IsFirstLoad))]
    [NotifyCanExecuteChangedFor(nameof(RemoveCommand), nameof(MoveCommand))]
    [NotifyCanExecuteChangedFor(nameof(ExportCommand))]
    public partial bool IsLoaded { get; private set; }

    /// <summary>A read or a change is in flight.</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(CanEdit), nameof(IsFirstLoad))]
    [NotifyCanExecuteChangedFor(nameof(RemoveCommand), nameof(MoveCommand))]
    [NotifyCanExecuteChangedFor(nameof(ExportCommand))]
    public partial bool IsBusy { get; private set; }

    public bool IsFirstLoad => IsBusy && !IsLoaded;

    public bool CanEdit => IsLoaded && !IsBusy;

    /// <summary>Why the last read or change failed; null after one that worked.</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasError))]
    public partial string? Error { get; private set; }

    public bool HasError => Error is not null;

    /// <summary>What the last import or export did, until the next change.</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasNotice))]
    public partial string? Notice { get; private set; }

    public bool HasNotice => Notice is not null;

    /// <summary>Both lists are empty: the view shows its empty page.</summary>
    [ObservableProperty]
    public partial bool IsEmpty { get; private set; }

    [ObservableProperty]
    public partial bool HasRows { get; private set; }

    /// <summary>The filter shows once lists were read and hold a rule.</summary>
    [ObservableProperty]
    public partial bool IsFilterShown { get; private set; }

    /// <summary>Rules exist, but none in the chosen list.</summary>
    [ObservableProperty]
    public partial bool IsFilteredEmpty { get; private set; }

    /// <summary>What the chosen list says while it holds no rule; Apps says how to add one.</summary>
    [ObservableProperty]
    public partial string FilteredEmpty { get; private set; } = Strings.RulesFilteredEmpty;

    /// <summary>No read worked yet: the view shows the error with Try again.</summary>
    [ObservableProperty]
    public partial bool IsLoadFailed { get; private set; }

    partial void OnFilterChanged(RuleFilter value) => Render();

    /// <summary>
    /// Follows the agent's status: the line on top, and a read when the agent's rule counts
    /// differ from the lists shown, such as after a change from the command line.
    /// </summary>
    public void Apply(AgentStatus status)
    {
        var connection = status.Connection ?? new ConnectionState();
        IsBypassed = (status.Routes?.HasAlways == true
                && status.Routes.Always == RouteState.Bypassed)
            || connection.StateCase == ConnectionState.StateOneofCase.Down;
        StateLine = connection.StateCase switch
        {
            _ when IsBypassed => Strings.RulesLineDown,
            ConnectionState.StateOneofCase.Connected => ConnectedLine(
                Names.For(connection.Connected.Selection?.Profile ?? Profile.Full),
                HubText.SelectedOfSeveral(status.Profiles)),
            ConnectionState.StateOneofCase.Connecting
                or ConnectionState.StateOneofCase.Reconnecting => Strings.RulesLineConnecting,
            _ => Strings.RulesLineOff,
        };
        var apps = status.AppRules ?? new AppRuleStatus();
        var hubs = HubText.InOrder(status.Profiles);
        if (!apps.Equals(_appStatus) || !hubs.SequenceEqual(_hubs))
        {
            _appStatus = apps;
            _hubs = hubs;
            Render();
        }
        if (IsLoaded && !IsBusy && status.Rules is { } counts && !Matches(counts))
        {
            LoadCommand.Execute(null);
        }
    }

    /// <summary>
    /// Takes the apps with adapters of their own, which their rules name;
    /// <paramref name="known"/> says whether the agent knows such adapters, so that an app's rule
    /// leads to them.
    /// </summary>
    public void SetAppAdapters(
        IReadOnlyList<(string App, string Prefers)> preferences,
        bool known)
    {
        _preferences = preferences;
        _knowsAppAdapters = known;
        Render();
    }

    private static string ConnectedLine(string profile, ProfileStatus? hub) =>
        hub is null
            ? Names.Format(Strings.RulesLineConnected, profile)
            : Names.Format(Strings.RulesLineConnectedTo, hub.Name, profile);

    /// <summary>
    /// How many always rules name each hub, by the hub's id; raised once lists were read.
    /// </summary>
    public event EventHandler<IReadOnlyDictionary<string, int>>? HubUsesChanged;

    /// <summary>The Add an app rule dialog, adding to the list the filter shows.</summary>
    public AppPicker CreateAppPicker() =>
        new(
            _apps,
            RuleText.MostSpecificFirst(_saved),
            Filter == RuleFilter.Never ? RuleList.Never : RuleList.Always,
            Through.For(_hubs, null));

    /// <summary>
    /// Adds the picker's app to its list. Returns true once the agent kept it; otherwise the
    /// dialog shows why and stays open.
    /// </summary>
    public async Task<bool> SaveAppPickerAsync(AppPicker picker)
    {
        if (picker.Build() is not { } value)
        {
            return false;
        }
        picker.IsSaving = true;
        picker.SaveError = null;
        var refusal = await ChangeAsync(async () => (await _gateway.AddRuleAsync(
            picker.List,
            value,
            DomainMatch.WithSubdomains,
            picker.ThroughValue,
            CancellationToken.None)).Error);
        picker.IsSaving = false;
        picker.SaveError = refusal;
        return refusal is null;
    }

    /// <summary>Reads the lists again; nothing happens while a change is in flight.</summary>
    [RelayCommand]
    private async Task LoadAsync()
    {
        if (IsBusy)
        {
            return;
        }
        IsBusy = true;
        Error = null;
        try
        {
            await ReadAsync();
        }
        finally
        {
            IsBusy = false;
            Render();
        }
    }

    /// <summary>The add dialog, or the edit dialog for <paramref name="row"/>.</summary>
    public RuleEditor CreateEditor(RuleRow? row)
    {
        var startList = Filter == RuleFilter.Never ? RuleList.Never : RuleList.Always;
        var others = RuleText.MostSpecificFirst(_saved)
            .Where(entry => row is null || !entry.Rule.Equals(row.Rule))
            .ToList();
        var via = row is null ? null : _via.GetValueOrDefault(row.Rule);
        return new RuleEditor(row, startList, others, Through.For(_hubs, via));
    }

    /// <summary>
    /// Adds the dialog's rule, or puts it in place of the one it edits. Returns true once the
    /// agent kept it; otherwise the dialog shows why and stays open.
    /// </summary>
    public async Task<bool> SaveEditorAsync(RuleEditor editor)
    {
        if (editor.Build() is not { } value)
        {
            return false;
        }
        editor.IsSaving = true;
        editor.SaveError = null;
        var refusal = await ChangeAsync(async () =>
            editor.Editing is { } row
                ? (await _gateway.UpdateRuleAsync(
                    row.Rule,
                    editor.List,
                    value,
                    editor.Match,
                    editor.ThroughValue,
                    CancellationToken.None)).Error
                : (await _gateway.AddRuleAsync(
                    editor.List,
                    value,
                    editor.Match,
                    editor.ThroughValue,
                    CancellationToken.None)).Error);
        editor.IsSaving = false;
        editor.SaveError = refusal;
        return refusal is null;
    }

    private bool CanChangeRow(RuleRow? row) => CanEdit && row is not null;

    /// <summary>Moves a rule to the other list, at its end.</summary>
    [RelayCommand(CanExecute = nameof(CanChangeRow))]
    private Task MoveAsync(RuleRow? row) =>
        row is null
            ? Task.CompletedTask
            : ChangeAsync(async () => (await _gateway.UpdateRuleAsync(
                row.Rule,
                RuleText.Other(row.List),
                row.Value,
                RuleText.Match(row.Rule),
                null,
                CancellationToken.None)).Error);

    /// <summary>Removes a rule at once; it asks nothing, as the design draws it.</summary>
    [RelayCommand(CanExecute = nameof(CanChangeRow))]
    private Task RemoveAsync(RuleRow? row) =>
        row is null
            ? Task.CompletedTask
            : ChangeAsync(async () =>
                (await _gateway.RemoveRuleAsync(row.Rule, CancellationToken.None)).Error);

    /// <summary>
    /// Asks for a rules file and the agent's dry run of it. Returns the preview to confirm, or
    /// null when the user cancelled or the file can't be imported, which sets the error.
    /// </summary>
    public async Task<RuleImportPreview?> PreviewImportAsync()
    {
        if (!CanEdit || await _picker.PickAsync() is not { } file)
        {
            return null;
        }
        Notice = null;
        var problem = file.Content switch
        {
            null => Strings.ErrorRulesFileUnreadable,
            { Length: 0 } => Strings.ErrorRulesFileEmpty,
            { Length: > PickedFile.MaxBytes } => Strings.ErrorRulesFileTooLarge,
            _ => null,
        };
        if (problem is not null || file.Content is not { } content)
        {
            Error = problem;
            return null;
        }
        IsBusy = true;
        Error = null;
        try
        {
            var response = await _gateway.ImportRulesAsync(
                content,
                dryRun: true,
                CancellationToken.None);
            if (response.Error is { } error)
            {
                Error = Names.For(error);
                return null;
            }
            return new RuleImportPreview(
                file.Name,
                content,
                response.Report,
                hasAppAdapters: _preferences.Count > 0);
        }
        catch (AgentException)
        {
            Error = ProductInfo.Fill(Strings.ErrorUnavailable);
            return null;
        }
        finally
        {
            IsBusy = false;
            Render();
        }
    }

    /// <summary>Imports the previewed file; returns true once the agent added its rules.</summary>
    public async Task<bool> ImportAsync(RuleImportPreview preview)
    {
        RuleImport? report = null;
        var refusal = await ChangeAsync(async () =>
        {
            var response = await _gateway.ImportRulesAsync(
                preview.Content,
                dryRun: false,
                CancellationToken.None);
            report = response.Report;
            return response.Error;
        });
        if (refusal is not null || report is null)
        {
            return false;
        }
        Notice = RuleImportPreview.Notice(report);
        return true;
    }

    private bool CanExport() => CanEdit;

    /// <summary>Saves both lists as a rules file where the user picks.</summary>
    [RelayCommand(CanExecute = nameof(CanExport))]
    private async Task ExportAsync()
    {
        IsBusy = true;
        Error = null;
        Notice = null;
        try
        {
            var response = await _gateway.ExportRulesAsync(CancellationToken.None);
            if (response.Error is { } error)
            {
                Error = Names.For(error);
                return;
            }
            var saved = await _saver.SaveAsync([response.File]);
            if (saved == SaveResult.Saved)
            {
                Notice = Strings.RulesExported;
            }
            else if (saved != SaveResult.Cancelled)
            {
                Error = Strings.ErrorRulesNotSaved;
            }
        }
        catch (AgentException)
        {
            Error = ProductInfo.Fill(Strings.ErrorUnavailable);
        }
        finally
        {
            IsBusy = false;
            Render();
        }
    }

    /// <summary>
    /// Runs one change, then reads the lists again. Returns the agent's refusal worded, or null
    /// once it kept the change.
    /// </summary>
    private async Task<string?> ChangeAsync(Func<Task<Error?>> change)
    {
        if (!CanEdit)
        {
            return ProductInfo.Fill(Strings.ErrorBusy);
        }
        IsBusy = true;
        Error = null;
        Notice = null;
        try
        {
            if (await change() is { } error)
            {
                Error = Names.For(error);
                return Error;
            }
            await ReadAsync();
            return null;
        }
        catch (AgentException)
        {
            Error = ProductInfo.Fill(Strings.ErrorUnavailable);
            return Error;
        }
        finally
        {
            IsBusy = false;
            Render();
        }
    }

    private async Task ReadAsync()
    {
        try
        {
            var response = await _gateway.ListRulesAsync(CancellationToken.None);
            if (response.Error is { } error)
            {
                Error = Names.For(error);
                return;
            }
            Take(response.Rules ?? new RuleLists());
            IsLoaded = true;
        }
        catch (AgentException)
        {
            Error = ProductInfo.Fill(Strings.ErrorUnavailable);
        }
    }

    /// <summary>Keeps the lists read, each rule apart from the hub it names.</summary>
    private void Take(RuleLists lists)
    {
        _via = [];
        foreach (var rule in lists.Always)
        {
            if (rule.HasProfile)
            {
                var hub = rule.Profile;
                rule.ClearProfile();
                _via[rule] = hub;
            }
        }
        _saved = lists;
        HubUsesChanged?.Invoke(
            this,
            _via.Values.GroupBy(hub => hub).ToDictionary(uses => uses.Key, uses => uses.Count()));
    }

    private RowHub HubOf(RoutingRule rule, RuleList list) =>
        RowHub.Of(_hubs, list, _via.GetValueOrDefault(rule));

    private bool Matches(RuleCounts counts) =>
        counts.Always == _saved.Always.Count && counts.Never == _saved.Never.Count;

    private void Render()
    {
        var ordered = RuleText.MostSpecificFirst(_saved);
        Rows =
        [
            .. ordered
                .Where(entry => Filter switch
                {
                    RuleFilter.Always => entry.List == RuleList.Always,
                    RuleFilter.Never => entry.List == RuleList.Never,
                    RuleFilter.Apps => RuleText.IsApp(entry.Rule),
                    _ => true,
                })
                .Select(entry => RuleText.IsApp(entry.Rule)
                    ? RuleRow.ForApp(
                        entry.Rule,
                        entry.List,
                        _apps.Describe(entry.Rule.App.Id),
                        _appStatus.NotEnforceable.Any(id =>
                            RuleText.SameApp(id, entry.Rule.App.Id)),
                        HubOf(entry.Rule, entry.List),
                        _preferences.FirstOrDefault(known =>
                            RuleText.SameApp(known.App, entry.Rule.App.Id)).Prefers,
                        _knowsAppAdapters)
                    : RuleRow.From(
                        entry.Rule,
                        entry.List,
                        ordered.FirstOrDefault(other =>
                            other.List != entry.List
                            && RuleText.Overrides(entry.Rule, other.Rule)).Rule,
                        HubOf(entry.Rule, entry.List))),
        ];
        var always = _saved.Always.Count;
        var never = _saved.Never.Count;
        var apps = ordered.Count(entry => RuleText.IsApp(entry.Rule));
        AllLabel = Names.Format(Strings.RulesFilterAll, always + never);
        AlwaysLabel = Names.Format(Strings.RulesFilterAlways, always);
        NeverLabel = Names.Format(Strings.RulesFilterNever, never);
        AppsLabel = Names.Format(Strings.RulesFilterApps, apps);
        AppsNote = apps == 0 ? null : _appStatus.Enforcement switch
        {
            AppEnforcement.Exact => null,
            AppEnforcement.BestEffort => ProductInfo.Fill(Strings.AppsBestEffort),
            _ => Strings.AppsNotYet,
        };
        IsAppsNoteWarning = AppsNote is not null
            && _appStatus.Enforcement is not AppEnforcement.BestEffort;
        IsEmpty = IsLoaded && always + never == 0;
        IsFilterShown = IsLoaded && !IsEmpty;
        HasRows = Rows.Count > 0;
        IsFilteredEmpty = IsLoaded && !IsEmpty && !HasRows;
        FilteredEmpty = Filter == RuleFilter.Apps
            ? Strings.AppRulesEmpty
            : Strings.RulesFilteredEmpty;
        IsLoadFailed = !IsLoaded && Error is not null;
    }
}
