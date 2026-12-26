using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using GrouPN.Agent.V1;

namespace GrouPN.ViewModels.Rules;

/// <summary>One application in the picker's list.</summary>
/// <param name="Line">"Running · C:\…\Discord.exe", or the Store app note.</param>
/// <param name="AccessibleName">The row as a screen reader says it.</param>
/// <param name="CanChoose">False for an app that can't be chosen here; its line says why.</param>
public sealed record AppChoice(
    AppCandidate App,
    string Line,
    string AccessibleName,
    bool CanChoose = true)
{
    public string Name => App.Name;

    public string Path => App.Path;
}

/// <summary>
/// The Add an app rule dialog: the Start menu's apps and the running ones in one list with a
/// search, Browse for an app…, and the list to add the rule to. Nothing chosen is said when Add
/// is pressed, not before; an app either list holds already is refused with where it is. The
/// dialog for an app's own adapters starts with the same apps.
/// </summary>
public sealed partial class AppPicker : ObservableObject
{
    public const int AlwaysIndex = 0;

    public const int NeverIndex = 1;

    private readonly IAppCatalog _catalog;
    private readonly IReadOnlyList<(RoutingRule Rule, RuleList List)> _existing;
    // The apps with adapters of their own, when one is picked for that.
    private readonly IReadOnlyList<string> _withAdapters = [];
    private IReadOnlyList<AppCandidate> _all = [];
    private bool _failed;
    private bool _loaded;

    internal AppPicker(
        IAppCatalog catalog,
        IReadOnlyList<(RoutingRule Rule, RuleList List)> existing,
        RuleList startList,
        Through? through)
    {
        Through = through;
        _catalog = catalog;
        _existing = existing;
        ListIndex = startList == RuleList.Never ? NeverIndex : AlwaysIndex;
    }

    /// <summary>
    /// The first step of giving an app adapters of its own. An app with a rule can be chosen;
    /// one in <paramref name="withAdapters"/> has some already and can't be.
    /// </summary>
    internal AppPicker(IAppCatalog catalog, IReadOnlyList<string> withAdapters)
        : this(catalog, [], RuleList.Always, null) => _withAdapters = withAdapters;

    public IReadOnlyList<string> ListNames { get; } =
        [ProductInfo.Fill(Strings.RuleAddToAlways), Strings.RuleAddToNever];

    [ObservableProperty]
    public partial string Search { get; set; } = "";

    [ObservableProperty]
    public partial IReadOnlyList<AppChoice> Choices { get; private set; } = [];

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(SaveLabel))]
    public partial AppChoice? Chosen { get; set; }

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(IsThroughShown))]
    public partial int ListIndex { get; set; }

    /// <summary>The Through field; null with one hub.</summary>
    public Through? Through { get; }

    /// <summary>A never rule goes direct, so it has no hub to pick.</summary>
    public bool IsThroughShown => Through is not null && List == RuleList.Always;

    /// <summary>The picked hub's id; null for the selected one.</summary>
    internal string? ThroughValue => IsThroughShown ? Through?.Value : null;

    /// <summary>The list is being read: "Finding apps…".</summary>
    [ObservableProperty]
    public partial bool IsLoading { get; private set; }

    /// <summary>The search matches nothing: "No app matches "torrent"".</summary>
    [ObservableProperty]
    public partial string? NoMatch { get; private set; }

    public bool HasNoMatch => NoMatch is not null;

    /// <summary>
    /// The list is read and holds no app, with no search: "No apps found", or "Couldn't list
    /// the apps on this device" when reading them failed.
    /// </summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasNoApps))]
    [NotifyPropertyChangedFor(nameof(NoAppsHint))]
    public partial string? NoApps { get; private set; }

    public bool HasNoApps => NoApps is not null;

    /// <summary>What to do instead, under <see cref="NoApps"/>.</summary>
    public string NoAppsHint => _failed ? Strings.AppsFailedHint : Strings.AppNoMatchHint;

    /// <summary>A sentence for a screen reader: how many apps were found, or the app Browse chose.</summary>
    public event EventHandler<string>? Announced;

    /// <summary>Why the app can't be added: nothing chosen, or it is in a list already.</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasChoiceError))]
    public partial string? ChoiceError { get; private set; }

    public bool HasChoiceError => ChoiceError is not null;

    /// <summary>Why the agent refused the last save; null before one.</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasSaveError))]
    public partial string? SaveError { get; internal set; }

    public bool HasSaveError => SaveError is not null;

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(CanSave))]
    public partial bool IsSaving { get; internal set; }

    public bool CanSave => !IsSaving;

    /// <summary>"Add Firefox" once an app is chosen, else "Add rule".</summary>
    public string SaveLabel =>
        Chosen is { } chosen ? Names.Format(Strings.AddApp, chosen.Name) : Strings.AddRule;

    public RuleList List => ListIndex == NeverIndex ? RuleList.Never : RuleList.Always;

    partial void OnSearchChanged(string value) => Filter();

    partial void OnChosenChanged(AppChoice? value) => ChoiceError = null;

    partial void OnListIndexChanged(int value) => ChoiceError = null;

    /// <summary>
    /// Reads the device's applications once, when the dialog opens; a read that fails leaves
    /// Browse as the way to add an app.
    /// </summary>
    [RelayCommand]
    private async Task LoadAsync()
    {
        if (_loaded)
        {
            return;
        }
        _loaded = true;
        IsLoading = true;
        try
        {
            _all = [.. (await _catalog.ListAsync())
                .OrderBy(app => app.Name, StringComparer.CurrentCultureIgnoreCase)];
            _failed = false;
        }
        catch (Exception error) when (error is IOException
            or UnauthorizedAccessException
            or InvalidOperationException
            or System.ComponentModel.Win32Exception
            or System.Security.SecurityException)
        {
            _all = [];
            _failed = true;
        }
        finally
        {
            IsLoading = false;
            Filter();
        }
        Announced?.Invoke(this, _all.Count switch
        {
            0 => Names.Format(
                Strings.AppsNoteSpoken,
                _failed ? Strings.AppsFailed : Strings.AppsNone,
                NoAppsHint),
            1 => Strings.AppsFoundOne,
            var count => Names.Format(Strings.AppsFoundMany, count),
        });
    }

    /// <summary>Browse for an app…: the executable picked joins the list, chosen.</summary>
    [RelayCommand]
    private async Task BrowseAsync()
    {
        if (await _catalog.BrowseAsync() is not { } app)
        {
            return;
        }
        if (!_all.Any(known => RuleText.SameApp(known.Path, app.Path)))
        {
            _all = [app, .. _all];
        }
        Search = "";
        Filter();
        Chosen = Choices.FirstOrDefault(choice => RuleText.SameApp(choice.Path, app.Path));
        if (Chosen is { } chosen)
        {
            Announced?.Invoke(this, Names.Format(Strings.AppBrowsed, chosen.Name));
        }
    }

    /// <summary>The value to add, "app:" and the path; null, with the reason shown, when none.</summary>
    internal string? Build()
    {
        if (Chosen is not { } chosen)
        {
            ChoiceError = Strings.AppNoneChosen;
            return null;
        }
        foreach (var (rule, list) in _existing)
        {
            if (RuleText.IsApp(rule) && RuleText.SameApp(rule.App.Id, chosen.Path))
            {
                ChoiceError = Names.Format(
                    list == List ? Strings.RuleAlreadyInSame : Strings.RuleAlreadyInOther,
                    chosen.Name,
                    RuleText.ListName(list));
                return null;
            }
        }
        ChoiceError = null;
        return RuleText.AppPrefix + chosen.Path;
    }

    /// <summary>
    /// The app to give adapters of its own; null, with the reason shown, when none is chosen or
    /// the one Browse found has some.
    /// </summary>
    internal AppCandidate? BuildApp()
    {
        ChoiceError = Chosen switch
        {
            null => Strings.AppNoneChosen,
            { CanChoose: false } taken => Names.Format(Strings.AppAdaptersTaken, taken.Name),
            _ => null,
        };
        return ChoiceError is null ? Chosen?.App : null;
    }

    private void Filter()
    {
        var search = Search.Trim();
        var shown = search.Length == 0
            ? _all
            : _all.Where(app =>
                app.Name.Contains(search, StringComparison.CurrentCultureIgnoreCase)
                || app.Path.Contains(search, StringComparison.OrdinalIgnoreCase)).ToList();
        Choices = [.. shown.Select(Choice)];
        NoMatch = !IsLoading && search.Length > 0 && Choices.Count == 0
            ? Names.Format(Strings.AppNoMatch, search)
            : null;
        OnPropertyChanged(nameof(HasNoMatch));
        NoApps = !IsLoading && search.Length == 0 && _all.Count == 0
            ? (_failed ? Strings.AppsFailed : Strings.AppsNone)
            : null;
        if (Chosen is { } chosen && !Choices.Any(choice => choice.Path == chosen.Path))
        {
            Chosen = null;
        }
    }

    private AppChoice Choice(AppCandidate app)
    {
        var line = app.IsStoreApp ? Strings.AppStoreNote
            : app.IsRunning ? Names.Format(Strings.AppRunningLine, app.Path)
            : app.Path;
        var inList = _existing
            .Where(entry => RuleText.IsApp(entry.Rule)
                && RuleText.SameApp(entry.Rule.App.Id, app.Path))
            .Select(entry => Names.Format(Strings.AppInList, RuleText.ListName(entry.List)))
            .FirstOrDefault();
        if (inList is not null)
        {
            line = string.Join(Strings.LineSeparator, inList, line);
        }
        var taken = _withAdapters.Any(known => RuleText.SameApp(known, app.Path));
        if (taken)
        {
            line = Strings.AppAdaptersTakenLine;
        }
        return new AppChoice(
            app,
            line,
            string.Join(Strings.NameSeparator, app.Name, line),
            CanChoose: !taken);
    }
}
