using CommunityToolkit.Mvvm.ComponentModel;
using GrouPN.Agent.V1;
using GrouPN.ViewModels.Agent;
using GrouPN.ViewModels.Hubs;
using GrouPN.ViewModels.Rules;

namespace GrouPN.ViewModels.Network;

/// <summary>One app that prefers adapters of its own, on the Network adapters page.</summary>
/// <param name="App">The app as a rule names it: its executable's path.</param>
/// <param name="Prefers">"Prefers Wi-Fi, then Ethernet 2".</param>
/// <param name="Uses">"Uses Wi-Fi now"; null for an app the agent can't hold to its adapters.</param>
/// <param name="Note">Why it does not simply use its first adapter.</param>
/// <param name="IsWarning">Its adapters can't hold at all: the note shows as a warning.</param>
public sealed record AppAdaptersRow(
    string App,
    string Name,
    bool IsFound,
    string Prefers,
    string? Uses,
    string? Note,
    bool IsWarning)
{
    public bool HasUses => Uses is not null;

    public bool HasNote => Note is not null && !IsWarning;

    public bool HasWarning => Note is not null && IsWarning;

    /// <summary>The row as a screen reader says it.</summary>
    public string AccessibleName => string.Join(
        Strings.NameSeparator,
        new[] { Name, Prefers, Uses, Note }.Where(part => part is not null));

    /// <summary>The row's menu button: "More for Firefox".</summary>
    public string MenuName => Names.Format(Strings.AppAdaptersMore, Name);

    public string RemoveLabel => Names.Format(Strings.AppAdaptersRemove, Name);
}

/// <summary>
/// Adapters for apps, the second part of the Network adapters page (v0.3 M4.2,
/// design/screens/ScreenAppAdapters.dc.html): the apps that prefer adapters of their own, the
/// adapter each uses now and why it isn't the first one. The contract calls these adapter
/// exceptions. An agent before contract revision 28 has none, and then nothing here shows.
/// </summary>
public sealed partial class AppAdaptersViewModel : ObservableObject
{
    /// <summary>The most adapters an app can prefer, as the agent takes.</summary>
    public const int Limit = 4;

    private readonly IAgentGateway _gateway;
    private readonly IAppCatalog _apps;
    private IReadOnlyList<AdapterExceptionStatus> _entries = [];
    private IReadOnlyList<ProfileStatus> _hubs = [];
    // Whether this stream's agent was asked if it knows adapters for apps.
    private bool _asked;

    public AppAdaptersViewModel(IAgentGateway gateway, IAppCatalog apps)
    {
        _gateway = gateway;
        _apps = apps;
    }

    public static string StandingNote => ProductInfo.Fill(Strings.AppAdaptersStanding);

    /// <summary>
    /// An app's adapters were kept or removed: the app, and what a screen reader says.
    /// </summary>
    public event EventHandler<(string App, string Text)>? Changed;

    /// <summary>What the apps' rules say of their adapters changed.</summary>
    public event EventHandler? PreferencesChanged;

    /// <summary>
    /// Whether the agent knows adapters for apps: nothing on them shows until it says so.
    /// </summary>
    [ObservableProperty]
    public partial bool IsKnown { get; private set; }

    [ObservableProperty]
    public partial IReadOnlyList<AppAdaptersRow> Rows { get; private set; } = [];

    [ObservableProperty]
    public partial bool HasRows { get; private set; }

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(CanEdit))]
    public partial bool IsBusy { get; private set; }

    public bool CanEdit => !IsBusy;

    /// <summary>Why the last removal failed; the dialog shows its own errors.</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasError))]
    public partial string? Error { get; private set; }

    public bool HasError => Error is not null;

    /// <summary>Each app's "Prefers Wi-Fi", which its rule says too.</summary>
    public IReadOnlyList<(string App, string Prefers)> Preferences =>
        [.. Rows.Select(row => (row.App, row.Prefers))];

    internal IReadOnlyList<AdapterStatus> Adapters { get; private set; } = [];

    /// <summary>The open dialog follows the adapters as they come and go.</summary>
    internal event EventHandler? AdaptersChanged;

    partial void OnIsKnownChanged(bool value) =>
        PreferencesChanged?.Invoke(this, EventArgs.Empty);

    /// <summary>Takes a status from the agent's stream.</summary>
    public void Apply(AgentStatus status)
    {
        _entries = [.. status.AdapterExceptions];
        _hubs = HubText.InOrder(status.Profiles);
        List<AdapterStatus> adapters = [.. status.Adapters];
        if (!adapters.SequenceEqual(Adapters))
        {
            Adapters = adapters;
            AdaptersChanged?.Invoke(this, EventArgs.Empty);
        }
        List<AppAdaptersRow> rows = [.. _entries.Select(Row)];
        // An unchanged list keeps its rows, so an open menu and the focus in it stay.
        if (!rows.SequenceEqual(Rows))
        {
            Rows = rows;
            HasRows = rows.Count > 0;
            PreferencesChanged?.Invoke(this, EventArgs.Empty);
        }
        if (rows.Count > 0)
        {
            IsKnown = true;
        }
    }

    /// <summary>
    /// Asks the agent once per stream whether it knows adapters for apps. A call that failed is
    /// made again with the next status.
    /// </summary>
    public async Task CheckAsync()
    {
        if (_asked)
        {
            return;
        }
        _asked = true;
        try
        {
            await _gateway.ListAppAdaptersAsync(CancellationToken.None);
            IsKnown = true;
        }
        catch (AgentOutdatedException)
        {
            IsKnown = false;
        }
        catch (AgentException)
        {
            _asked = false;
        }
    }

    /// <summary>The stream ended: another agent may answer next.</summary>
    public void SetLost() => _asked = false;

    /// <summary>Add app…: the dialog with the app first.</summary>
    public AppAdaptersDialogViewModel CreateDialog() =>
        new(this, new AppPicker(_apps, [.. _entries.Select(entry => entry.App)]), null);

    /// <summary>The dialog for an app that its row or its rule names.</summary>
    public AppAdaptersDialogViewModel CreateDialog(string app, string name) =>
        new(this, null, CreateEditor(app, name));

    internal AppAdaptersEditor CreateEditor(string app, string name)
    {
        var entry = _entries.FirstOrDefault(entry => RuleText.SameApp(entry.App, app));
        return new AppAdaptersEditor(
            this,
            // The name the agent has replaces its adapters rather than add another app.
            entry?.App ?? app,
            name,
            [.. (entry?.Adapters ?? []).Select(adapter => adapter.Id)],
            isNew: entry is null,
            isFirst: _entries.Count == 0);
    }

    /// <summary>
    /// Sends the dialog's adapters. Returns true once the agent kept them; otherwise the dialog
    /// shows why and stays open.
    /// </summary>
    public async Task<bool> SaveAsync(AppAdaptersEditor editor)
    {
        if (!editor.CanSave || IsBusy)
        {
            return false;
        }
        var wanted = new AdapterException { App = editor.App };
        wanted.Adapters.Add(editor.Chosen);
        editor.IsSaving = true;
        editor.SaveError = null;
        var refusal = await ChangeAsync(async () =>
            (await _gateway.SetAppAdaptersAsync(wanted, CancellationToken.None)).Error);
        editor.IsSaving = false;
        editor.SaveError = refusal;
        if (refusal is not null)
        {
            return false;
        }
        Changed?.Invoke(this, (editor.App, Names.Format(
            Strings.AppAdaptersKept,
            editor.Name,
            PrefersLine(editor.Chosen))));
        return true;
    }

    /// <summary>
    /// Has an app follow the device's order again; it asks nothing, as removing a rule doesn't.
    /// </summary>
    public async Task RemoveAsync(AppAdaptersRow row)
    {
        if (IsBusy)
        {
            return;
        }
        Error = null;
        Error = await ChangeAsync(async () =>
            (await _gateway.ClearAppAdaptersAsync(row.App, CancellationToken.None)).Error);
        if (Error is null)
        {
            Changed?.Invoke(this, (row.App, Names.Format(Strings.AppAdaptersCleared, row.Name)));
        }
    }

    /// <summary>
    /// Runs one change. Returns why it failed, worded, or null once the agent kept it; the rows
    /// follow the agent's next status.
    /// </summary>
    private async Task<string?> ChangeAsync(Func<Task<Error?>> change)
    {
        IsBusy = true;
        try
        {
            return await change() is { } error ? Names.For(error) : null;
        }
        catch (AgentException)
        {
            return ProductInfo.Fill(Strings.ErrorUnavailable);
        }
        finally
        {
            IsBusy = false;
        }
    }

    private AppAdaptersRow Row(AdapterExceptionStatus entry)
    {
        var found = _apps.Describe(entry.App);
        var uses = entry.HasInUse
            ? Names.Format(Strings.AppUses, NameOf(entry.InUse))
            : Strings.AppUsesDeviceOrder;
        return new AppAdaptersRow(
            entry.App,
            found?.Name ?? RuleRow.FileName(entry.App),
            found is not null,
            PrefersLine(entry.Adapters.Select(adapter => adapter.Id)),
            entry.NotEnforceable ? null : uses,
            entry.NotEnforceable ? Strings.AppAdaptersNotEnforceable : Why(entry),
            entry.NotEnforceable);
    }

    private string PrefersLine(IEnumerable<string> adapters) =>
        Names.Format(
            Strings.AppPrefers,
            string.Join(Strings.AppPrefersThen, adapters.Select(NameOf)));

    /// <summary>
    /// The adapter's name in a sentence. One that isn't here has only an id, which on Windows is
    /// a GUID nobody knows it by.
    /// </summary>
    internal string NameOf(string id) =>
        Adapters.FirstOrDefault(adapter => adapter.Id == id) is { } known
        && !AdapterText.IsNameless(known)
            ? AdapterText.NameOf(known)
            : Strings.AppAdapterNotHere;

    /// <summary>
    /// Why an adapter before the one in use is not used, or which hubs the one in use does not
    /// reach.
    /// </summary>
    private string? Why(AdapterExceptionStatus entry)
    {
        var passedOver = entry.Adapters
            .TakeWhile(adapter => !entry.HasInUse || adapter.Id != entry.InUse)
            .Select(adapter => AdapterText.Reason(adapter, NameOf(adapter.Id)))
            .FirstOrDefault(reason => reason is not null);
        if (passedOver is not null || !entry.HasInUse)
        {
            return passedOver;
        }
        var used = entry.Adapters.FirstOrDefault(adapter => adapter.Id == entry.InUse);
        var silent = _hubs
            .Where(hub => used?.FailingHubs.Contains(hub.Id) == true)
            .Select(hub => hub.Name)
            .ToList();
        return silent.Count == 0 ? null : Names.Format(
            silent.Count == 1 ? Strings.AppHubBlocked : Strings.AppHubsBlocked,
            Names.Join(silent),
            NameOf(entry.InUse));
    }
}
