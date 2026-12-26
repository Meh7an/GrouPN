using CommunityToolkit.Mvvm.ComponentModel;
using GrouPN.Agent.V1;
using GrouPN.ViewModels.Rules;

namespace GrouPN.ViewModels.Network;

/// <summary>One chosen adapter in the dialog.</summary>
/// <param name="IdLine">The id of an adapter that has no name here, under the row's name.</param>
/// <param name="Place">Its place, from 1.</param>
/// <param name="State">"Ready", "Not connected now".</param>
public sealed record ChosenAdapter(
    string Id,
    string Name,
    string? IdLine,
    int Place,
    int Count,
    string State)
{
    public bool HasIdLine => IdLine is not null;

    public bool CanMoveUp => Place > 1;

    public bool CanMoveDown => Place < Count;

    public string PlaceText => Names.Format("{0}", Place);

    public string MoveUpName => Names.Format(Strings.AppAdapterMoveUp, Name);

    public string MoveDownName => Names.Format(Strings.AppAdapterMoveDown, Name);

    public string RemoveName => Names.Format(Strings.AppAdapterRemove, Name);

    /// <summary>"Wi-Fi, 1 of 2, Ready".</summary>
    public string AccessibleName => string.Join(
        Strings.NameSeparator,
        Name,
        Names.Format(Strings.AppAdapterPlace, Place, Count),
        State);
}

/// <summary>An adapter the dialog's Add adapter menu offers.</summary>
public sealed record AdapterOption(string Id, string Name, string State)
{
    /// <summary>"Ethernet · In use: tunnel and direct traffic".</summary>
    public string Label => string.Join(Strings.LineSeparator, Name, State);
}

/// <summary>The dialog's second step: one app's adapters, in order.</summary>
public sealed partial class AppAdaptersEditor : ObservableObject
{
    private readonly AppAdaptersViewModel _page;
    private readonly List<string> _chosen;
    private readonly bool _isNew;

    internal AppAdaptersEditor(
        AppAdaptersViewModel page,
        string app,
        string name,
        IEnumerable<string> chosen,
        bool isNew,
        bool isFirst)
    {
        _page = page;
        _chosen = [.. chosen];
        _isNew = isNew;
        App = app;
        Name = name;
        HasWarning = isFirst;
        Render();
        page.AdaptersChanged += OnAdaptersChanged;
    }

    /// <summary>
    /// A move, an addition or a removal: the adapter that keeps the focus, and what a screen
    /// reader says.
    /// </summary>
    public event EventHandler<(string Id, string Text)>? Changed;

    internal string App { get; }

    internal string Name { get; }

    internal IReadOnlyList<string> Chosen => _chosen;

    /// <summary>"Adapters for Firefox".</summary>
    public string Title => Names.Format(Strings.AppAdaptersFor, Name);

    public string Intro => Names.Format(Strings.AppAdaptersOrder, Name);

    public string ListName => Names.Format(Strings.AppAdaptersList, Name);

    /// <summary>The first app changes what the agent does with all of the device's traffic.</summary>
    public bool HasWarning { get; }

    public string WarningTitle => Names.Format(Strings.AppAdaptersWarningTitle, Name);

    public static string Warning => ProductInfo.Fill(Strings.AppAdaptersWarning);

    /// <summary>"Add Firefox", or "Save changes" for an app that has adapters already.</summary>
    public string SaveLabel =>
        _isNew ? Names.Format(Strings.AddApp, Name) : Strings.AppAdaptersSave;

    [ObservableProperty]
    public partial IReadOnlyList<ChosenAdapter> Rows { get; private set; } = [];

    [ObservableProperty]
    public partial bool HasRows { get; private set; }

    /// <summary>
    /// The adapters that can be added: every one but GrouPN's own tunnel, the loopback and the
    /// chosen ones.
    /// </summary>
    [ObservableProperty]
    public partial IReadOnlyList<AdapterOption> Options { get; private set; } = [];

    /// <summary>The line under the list: the limit, or that an adapter must be chosen.</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasHint))]
    public partial string? Hint { get; private set; }

    public bool HasHint => Hint is not null;

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(CanEdit), nameof(CanSave), nameof(CanAdd))]
    public partial bool IsSaving { get; internal set; }

    public bool CanEdit => !IsSaving;

    public bool CanSave => _chosen.Count > 0 && !IsSaving;

    public bool CanAdd => !IsFull && !IsSaving && Options.Count > 0;

    /// <summary>Why the agent refused the last save; null before one.</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasSaveError))]
    public partial string? SaveError { get; internal set; }

    public bool HasSaveError => SaveError is not null;

    private bool IsFull => _chosen.Count >= AppAdaptersViewModel.Limit;

    public void Add(string id)
    {
        if (IsFull || IsSaving || _chosen.Contains(id))
        {
            return;
        }
        _chosen.Add(id);
        Render();
        SayPlace(id);
    }

    /// <summary>Removes an adapter; the focus goes to the one that takes its place.</summary>
    public void Remove(string id)
    {
        var at = _chosen.IndexOf(id);
        if (at < 0 || IsSaving)
        {
            return;
        }
        var name = RowName(id);
        _chosen.RemoveAt(at);
        Render();
        var next = _chosen.Count == 0 ? "" : _chosen[Math.Min(at, _chosen.Count - 1)];
        Changed?.Invoke(this, (next, Names.Format(Strings.AppAdapterRemoved, name)));
    }

    /// <summary>Moves an adapter one place up for a step of -1, or down for 1.</summary>
    public void Move(string id, int step)
    {
        var at = _chosen.IndexOf(id);
        var to = at + step;
        if (at < 0 || to < 0 || to >= _chosen.Count || IsSaving)
        {
            return;
        }
        (_chosen[at], _chosen[to]) = (_chosen[to], _chosen[at]);
        Render();
        SayPlace(id);
    }

    /// <summary>The dialog closed: the editor no longer follows the adapters.</summary>
    internal void Close() => _page.AdaptersChanged -= OnAdaptersChanged;

    private void OnAdaptersChanged(object? sender, EventArgs args) => Render();

    private void SayPlace(string id) =>
        Changed?.Invoke(this, (id, Names.Format(
            Strings.AppAdapterMoved,
            RowName(id),
            AdapterText.Ordinal(_chosen.IndexOf(id) + 1),
            _chosen.Count)));

    private AdapterStatus? Known(string id) =>
        _page.Adapters.FirstOrDefault(adapter => adapter.Id == id);

    /// <summary>The adapter's name as a row has it: "Adapter not on this device" without one.</summary>
    private string RowName(string id) =>
        Known(id) is { } known && !AdapterText.IsNameless(known)
            ? AdapterText.NameOf(known)
            : Strings.AdapterNotHere;

    private void Render()
    {
        List<ChosenAdapter> rows = [.. _chosen.Select((id, index) =>
        {
            var name = RowName(id);
            return new ChosenAdapter(
                id,
                name,
                name == Strings.AdapterNotHere ? id : null,
                index + 1,
                _chosen.Count,
                Known(id) is { } known ? AdapterText.ChoiceState(known) : Strings.AdapterAbsent);
        })];
        if (!rows.SequenceEqual(Rows))
        {
            Rows = rows;
        }
        List<AdapterOption> options =
        [
            .. _page.Adapters
                .Where(adapter => !_chosen.Contains(adapter.Id)
                    && !(adapter.HasSkipped && adapter.Skipped
                        is AdapterSkip.GroupnTunnel or AdapterSkip.Loopback))
                .Select(adapter => new AdapterOption(
                    adapter.Id,
                    AdapterText.IsNameless(adapter) ? adapter.Id : AdapterText.NameOf(adapter),
                    AdapterText.ChoiceState(adapter))),
        ];
        if (!options.SequenceEqual(Options))
        {
            Options = options;
        }
        HasRows = rows.Count > 0;
        Hint = IsFull ? Names.Format(Strings.AppAdaptersLimit, AppAdaptersViewModel.Limit)
            : rows.Count == 0 ? Strings.AppAdaptersNone
            : null;
        OnPropertyChanged(nameof(CanSave));
        OnPropertyChanged(nameof(CanAdd));
    }
}

/// <summary>
/// The dialog for an app's own adapters: from Add app… it chooses the app first, then its
/// adapters, with Back between the two.
/// </summary>
public sealed partial class AppAdaptersDialogViewModel : ObservableObject
{
    private const int LongestNameBesideBack = 8;

    private readonly AppAdaptersViewModel _page;

    internal AppAdaptersDialogViewModel(
        AppAdaptersViewModel page,
        AppPicker? picker,
        AppAdaptersEditor? editor)
    {
        _page = page;
        Picker = picker;
        Editor = editor;
    }

    /// <summary>The first step; null when the dialog opened for an app.</summary>
    public AppPicker? Picker { get; }

    /// <summary>The second step; null while the app is being chosen.</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(IsChoosing), nameof(IsOrdering), nameof(Title))]
    [NotifyPropertyChangedFor(nameof(PrimaryLabel), nameof(BackLabel), nameof(CanGoOn))]
    public partial AppAdaptersEditor? Editor { get; private set; }

    public bool IsChoosing => Editor is null;

    public bool IsOrdering => Editor is not null;

    /// <summary>"Choose an app", then "Adapters for Firefox".</summary>
    public string Title => Editor?.Title ?? Strings.AppAdaptersChoose;

    /// <summary>
    /// "Next", then "Add Firefox" or "Save changes". A dialog's button cuts what doesn't fit
    /// beside Back and Cancel, so there a long name makes it "Add app"; the title names the app.
    /// </summary>
    public string PrimaryLabel => Editor switch
    {
        null => Strings.AppAdaptersNext,
        { Name.Length: > LongestNameBesideBack } when Picker is not null =>
            Strings.AppAdaptersAddShort,
        var editor => editor.SaveLabel,
    };

    /// <summary>Empty where there is no step to go back to, which hides the button.</summary>
    public string BackLabel => Picker is not null && Editor is not null ? Strings.Back : "";

    /// <summary>Next says itself that no app is chosen; the last step needs an adapter.</summary>
    public bool CanGoOn => Editor?.CanSave ?? true;

    /// <summary>
    /// The dialog's main button: on to the adapters, or the save. Returns true once the agent
    /// kept them, so the dialog closes.
    /// </summary>
    public async Task<bool> GoOnAsync()
    {
        if (Editor is { } editor)
        {
            return await _page.SaveAsync(editor);
        }
        if (Picker?.BuildApp() is { } app)
        {
            Editor = _page.CreateEditor(app.Path, app.Name);
        }
        return false;
    }

    /// <summary>Back to the first step, which keeps its choice.</summary>
    public void GoBack()
    {
        if (Picker is not null && Editor is { IsSaving: false })
        {
            Editor = null;
        }
    }

    public void Close() => Editor?.Close();

    partial void OnEditorChanged(AppAdaptersEditor? oldValue, AppAdaptersEditor? newValue)
    {
        if (oldValue is not null)
        {
            oldValue.PropertyChanged -= OnEditorPropertyChanged;
            oldValue.Close();
        }
        if (newValue is not null)
        {
            newValue.PropertyChanged += OnEditorPropertyChanged;
        }
    }

    private void OnEditorPropertyChanged(
        object? sender,
        System.ComponentModel.PropertyChangedEventArgs args)
    {
        if (args.PropertyName == nameof(AppAdaptersEditor.CanSave))
        {
            OnPropertyChanged(nameof(CanGoOn));
        }
    }
}
