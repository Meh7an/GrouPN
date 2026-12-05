using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using GrouPN.Agent.V1;
using GrouPN.ViewModels.Agent;

namespace GrouPN.ViewModels.Local;

/// <summary>
/// This device's services page (design/screens/ScreenServices.dc.html): each service with a
/// switch that announces it or hides it from peers, plus add, edit and remove. The agent keeps
/// the list in any state and announces it once it reaches the server, so the page works while
/// off too. Every change sends the whole list, one change at a time, and the page then shows
/// the list as the agent saved it.
/// </summary>
public sealed partial class LocalServicesViewModel : ObservableObject
{
    /// <summary>The most services one device may announce, as the agent and server allow.</summary>
    public const int MaxServices = 64;

    private readonly IAgentGateway _gateway;
    private IReadOnlyList<LocalService> _saved = [];

    public LocalServicesViewModel(IAgentGateway gateway)
    {
        _gateway = gateway;
        Render();
    }

    public static string Intro => ProductInfo.Fill(Strings.LocalServicesIntro);

    [ObservableProperty]
    public partial IReadOnlyList<LocalServiceRow> Rows { get; private set; } = [];

    /// <summary>The Services view's link: "This device's services · 1 announced".</summary>
    [ObservableProperty]
    public partial string LinkLabel { get; private set; } = "";

    /// <summary>Whether a list was read since the app started.</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(CanEdit), nameof(CanAdd), nameof(IsFirstLoad))]
    [NotifyCanExecuteChangedFor(nameof(RemoveCommand))]
    public partial bool IsLoaded { get; private set; }

    /// <summary>A read or a save is in flight.</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(CanEdit), nameof(CanAdd), nameof(IsFirstLoad))]
    [NotifyCanExecuteChangedFor(nameof(RemoveCommand))]
    public partial bool IsBusy { get; private set; }

    /// <summary>The first read is in flight: the page shows it is loading.</summary>
    public bool IsFirstLoad => IsBusy && !IsLoaded;

    public bool CanEdit => IsLoaded && !IsBusy;

    public bool CanAdd => CanEdit && _saved.Count < MaxServices;

    /// <summary>Why the last read or save failed; null after one that worked.</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasError))]
    public partial string? Error { get; private set; }

    public bool HasError => Error is not null;

    [ObservableProperty]
    public partial bool IsEmpty { get; private set; }

    [ObservableProperty]
    public partial bool HasRows { get; private set; }

    /// <summary>No read worked yet: the page shows the error with Try again.</summary>
    [ObservableProperty]
    public partial bool IsLoadFailed { get; private set; }

    /// <summary>Says why the add button is off when the list is full.</summary>
    [ObservableProperty]
    public partial bool IsFull { get; private set; }

    public static string FullNote => Names.Format(Strings.ServicesFull, MaxServices);

    /// <summary>Reads the list again; nothing happens while a change is in flight.</summary>
    [RelayCommand]
    private async Task LoadAsync()
    {
        if (IsBusy)
        {
            return;
        }
        IsBusy = true;
        try
        {
            var response = await _gateway.ListLocalServicesAsync(CancellationToken.None);
            if (response.Error is { } error)
            {
                Error = Names.For(error);
                return;
            }
            _saved = [.. response.Services.Services];
            IsLoaded = true;
            Error = null;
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

    /// <summary>A row's switch moved. A refused change puts the switch back.</summary>
    public async Task SetAnnouncedAsync(LocalServiceRow row, bool announced)
    {
        if (row.Announced == announced || row.Index >= _saved.Count)
        {
            return;
        }
        var changed = _saved[row.Index].Clone();
        changed.Announced = announced;
        await SaveAsync(Replace(row.Index, changed));
    }

    private bool CanRemove(LocalServiceRow? row) => CanEdit && row is not null;

    [RelayCommand(CanExecute = nameof(CanRemove))]
    private Task RemoveAsync(LocalServiceRow? row) =>
        row is null || row.Index >= _saved.Count
            ? Task.CompletedTask
            : SaveAsync([.. _saved.Where((_, index) => index != row.Index)]);

    /// <summary>The add dialog, or the edit dialog for <paramref name="row"/>.</summary>
    public LocalServiceEditor CreateEditor(LocalServiceRow? row)
    {
        var editing = row is not null && row.Index < _saved.Count ? _saved[row.Index] : null;
        var others = _saved.Where((_, index) => editing is null || index != row!.Index).ToList();
        return new LocalServiceEditor(editing, others);
    }

    /// <summary>
    /// Saves the dialog's service, added or in place of <paramref name="row"/>. Returns true
    /// once the agent saved it; otherwise the dialog shows why and stays open.
    /// </summary>
    public async Task<bool> SaveEditorAsync(LocalServiceEditor editor, LocalServiceRow? row)
    {
        if (editor.Build() is not { } service)
        {
            return false;
        }
        var list = row is not null && row.Index < _saved.Count
            ? Replace(row.Index, service)
            : [.. _saved, service];
        editor.IsSaving = true;
        editor.SaveError = null;
        var saved = await SaveAsync(list);
        editor.IsSaving = false;
        editor.SaveError = saved ? null : Error;
        return saved;
    }

    private List<LocalService> Replace(int index, LocalService service) =>
        [.. _saved.Select((old, at) => at == index ? service : old)];

    private async Task<bool> SaveAsync(IReadOnlyList<LocalService> services)
    {
        if (!CanEdit)
        {
            Render();
            return false;
        }
        IsBusy = true;
        Error = null;
        try
        {
            var response = await _gateway.SetLocalServicesAsync(services, CancellationToken.None);
            if (response.Error is { } error)
            {
                Error = Names.For(error);
                return false;
            }
            _saved = [.. response.Services.Services];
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
            Render();
        }
    }

    private void Render()
    {
        Rows = [.. _saved.Select((local, index) => LocalServiceRow.From(local, index))];
        var announced = _saved.Count(local => local.Announced);
        LinkLabel = IsLoaded
            ? Names.Format(Strings.LocalServicesLink, announced)
            : Strings.LocalServicesTitle;
        IsEmpty = IsLoaded && _saved.Count == 0;
        HasRows = _saved.Count > 0;
        IsLoadFailed = !IsLoaded && Error is not null;
        IsFull = IsLoaded && _saved.Count >= MaxServices;
        OnPropertyChanged(nameof(CanAdd));
    }
}
