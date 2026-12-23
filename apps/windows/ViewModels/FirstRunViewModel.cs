using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using GrouPN.Agent.V1;
using GrouPN.ViewModels.Agent;
using GrouPN.ViewModels.Hubs;

namespace GrouPN.ViewModels;

/// <summary>The page a bundle file is chosen on.</summary>
public enum FirstRunStep
{
    /// <summary>No file yet: drop or choose one.</summary>
    Choose,
    /// <summary>The agent described the file; review it, then import.</summary>
    Review,
    /// <summary>The file was refused, with the reason beside it.</summary>
    FileError,
}

/// <summary>What importing the reviewed bundle does.</summary>
public enum ImportKind
{
    /// <summary>
    /// The device's first hub, or an agent before contract revision 25, which does not say.
    /// </summary>
    First,
    /// <summary>Another hub beside the ones here.</summary>
    Add,
    /// <summary>New keys and a new address for a hub that is here already.</summary>
    Replace,
}

/// <summary>The hubs already here and the selected one's profile, which an import follows.</summary>
/// <param name="Max">How many hubs the device can hold; 0 when the agent does not say.</param>
/// <param name="Profile">The profile in use, or the one the next connect uses.</param>
public sealed record HubsNow(IReadOnlyList<ProfileStatus> Hubs, uint Max, Profile? Profile)
{
    public static HubsNow None { get; } = new([], 0, null);
}

/// <summary>An import that went through.</summary>
/// <param name="AddedHub">The id of the hub it added; null for a first or a replaced one.</param>
/// <param name="Connect">
/// The added hub is to connect. That is a call of its own, so that a hub that cannot connect now
/// is still added, and its row on the Hubs page says why it is off.
/// </param>
public sealed record ImportDone(string? AddedHub, bool Connect);

/// <summary>
/// First run's single page (design S5): choose or drop the bundle, review what the agent read
/// from it, then import. The same page serves More, then Import bundle, and the Hubs page's Add
/// hub, where the review says whether the bundle adds a hub or replaces one.
/// </summary>
public sealed partial class FirstRunViewModel(IAgentGateway gateway, IFilePicker picker)
    : ObservableObject
{
    /// <summary>The largest file taken as a bundle; real bundles are a few kilobytes.</summary>
    public const int MaxBundleBytes = PickedFile.MaxBytes;

    private byte[]? _bundle;
    private string _hub = "";
    private string _hubName = "";
    private string _selectedHub = "";

    /// <summary>The hubs as they are now; the shell answers it from the status.</summary>
    public Func<HubsNow> Now { get; set; } = () => HubsNow.None;

    [ObservableProperty]
    [NotifyCanExecuteChangedFor(nameof(ImportAndConnectCommand), nameof(ImportOnlyCommand))]
    public partial FirstRunStep Step { get; private set; }

    [ObservableProperty]
    [NotifyCanExecuteChangedFor(
        nameof(ImportAndConnectCommand),
        nameof(ImportOnlyCommand),
        nameof(ChooseFileCommand))]
    public partial bool IsWorking { get; private set; }

    [ObservableProperty]
    public partial string FileName { get; private set; } = "";

    [ObservableProperty]
    public partial string Device { get; private set; } = "";

    [ObservableProperty]
    public partial string Kind { get; private set; } = "";

    [ObservableProperty]
    public partial string Address { get; private set; } = "";

    /// <summary>The profile to start with, as a picker index; Full by default.</summary>
    [ObservableProperty]
    public partial int StartProfileIndex { get; set; } = Names.IndexOf(Profile.Full);

    /// <summary>Why the file was refused, shown at the file.</summary>
    [ObservableProperty]
    public partial string? FileError { get; private set; }

    /// <summary>Why an import of a reviewed file failed.</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasImportError))]
    public partial string? ImportError { get; private set; }

    /// <summary>For XAML, which cannot test a string that turns null (x:Bind functions).</summary>
    public bool HasImportError => ImportError is not null;

    /// <summary>What importing the reviewed bundle does; First without one.</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(
        nameof(IsFirst),
        nameof(IsAdd),
        nameof(IsReplace),
        nameof(HasSecondImport),
        nameof(AddressLabel),
        nameof(ImportLabel),
        nameof(ImportOnlyLabel),
        nameof(KeysNote),
        nameof(Title),
        nameof(HubNote),
        nameof(HasHubNote),
        nameof(NameError),
        nameof(HasNameError))]
    [NotifyCanExecuteChangedFor(nameof(ImportAndConnectCommand), nameof(ImportOnlyCommand))]
    public partial ImportKind ImportKind { get; private set; }

    public bool IsFirst => ImportKind == ImportKind.First;

    public bool IsAdd => ImportKind == ImportKind.Add;

    public bool IsReplace => ImportKind == ImportKind.Replace;

    /// <summary>A hub can be added without connecting it; a replaced one stays as it was.</summary>
    public bool HasSecondImport => !IsReplace;

    /// <summary>The page's title once a bundle for another hub is reviewed.</summary>
    public string? Title => ImportKind switch
    {
        ImportKind.Add => Strings.AddHubTitle,
        ImportKind.Replace => Names.Format(Strings.ReplaceHub, _hubName),
        _ => null,
    };

    public string AddressLabel => IsReplace ? Strings.ReviewNewAddress : Strings.ReviewAddress;

    /// <summary>The replaced hub's address before the import.</summary>
    [ObservableProperty]
    public partial string AddressNow { get; private set; } = "";

    public string ImportLabel => ImportKind switch
    {
        ImportKind.Add => Strings.AddAndConnect,
        ImportKind.Replace => Names.Format(Strings.ReplaceHub, _hubName),
        _ => Strings.ImportAndConnect,
    };

    public string ImportOnlyLabel => IsAdd ? Strings.AddOnly : Strings.ImportOnly;

    public string KeysNote => IsFirst ? ProductText.KeysNotice : Strings.AddHubKeys;

    /// <summary>The name the added hub gets, as typed.</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(NameError), nameof(HasNameError), nameof(HubNote))]
    [NotifyCanExecuteChangedFor(nameof(ImportAndConnectCommand), nameof(ImportOnlyCommand))]
    public partial string HubName { get; set; } = "";

    /// <summary>What is wrong with the added hub's name.</summary>
    public string? NameError => IsAdd ? HubText.NameProblem(HubName) : null;

    public bool HasNameError => NameError is not null;

    /// <summary>What the import changes; null for a first hub.</summary>
    public string? HubNote => ImportKind switch
    {
        ImportKind.Add => Names.Format(
            Strings.AddHubNote,
            _selectedHub,
            NameError is null ? HubName.Trim() : Strings.AddHubThis),
        ImportKind.Replace => Names.Format(Strings.ReplaceHubNote, _hubName),
        _ => null,
    };

    public bool HasHubNote => !IsFirst;

    /// <summary>Why the bundle's hub cannot be added; null while there is room for it.</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasLimitNote))]
    [NotifyCanExecuteChangedFor(nameof(ImportAndConnectCommand), nameof(ImportOnlyCommand))]
    public partial string? LimitNote { get; private set; }

    public bool HasLimitNote => LimitNote is not null;

    /// <summary>Raised once a bundle is imported.</summary>
    public event EventHandler<ImportDone>? Imported;

    /// <summary>The review's Cancel, which leaves the page as Back does.</summary>
    public event EventHandler? Canceled;

    /// <summary>Goes back to the empty page.</summary>
    public void Reset()
    {
        _bundle = null;
        TakeHub(null);
        Step = FirstRunStep.Choose;
        FileName = "";
        FileError = null;
        ImportError = null;
        StartProfileIndex = Names.IndexOf(Profile.Full);
    }

    /// <summary>
    /// Reads a file the user picked or dropped, and asks the agent what it holds.
    /// </summary>
    public async Task LoadAsync(PickedFile file)
    {
        _bundle = null;
        FileName = file.Name;
        ImportError = null;
        if (file.Content is null)
        {
            Refuse(Strings.ErrorFileUnreadable);
            return;
        }
        if (file.Content.Length is 0 or > MaxBundleBytes)
        {
            Refuse(ProductInfo.Fill(Strings.ErrorNotABundle));
            return;
        }

        IsWorking = true;
        try
        {
            var response = await gateway.PreviewBundleAsync(file.Content, CancellationToken.None);
            if (response.ResultCase == PreviewBundleResponse.ResultOneofCase.Summary)
            {
                Show(response.Summary);
                _bundle = file.Content;
            }
            else
            {
                Refuse(response.Error is { } error
                    ? Names.For(error)
                    : ProductInfo.Fill(Strings.ErrorRefused));
            }
        }
        catch (AgentUnavailableException)
        {
            Refuse(ProductInfo.Fill(Strings.ErrorServiceNotRunning));
        }
        catch (AgentFaultException)
        {
            Refuse(ProductInfo.Fill(Strings.ErrorAgentFailure));
        }
        finally
        {
            IsWorking = false;
        }
    }

    private bool CanChoose() => !IsWorking;

    [RelayCommand(CanExecute = nameof(CanChoose))]
    private async Task ChooseFileAsync()
    {
        var file = await picker.PickAsync();
        if (file is not null)
        {
            await LoadAsync(file);
        }
    }

    private bool CanImport() =>
        Step == FirstRunStep.Review
        && !IsWorking
        && _bundle is not null
        && !HasLimitNote
        && !HasNameError;

    [RelayCommand(CanExecute = nameof(CanImport))]
    private Task ImportAndConnectAsync() => ImportAsync(connect: true);

    [RelayCommand(CanExecute = nameof(CanImport))]
    private Task ImportOnlyAsync() => ImportAsync(connect: false);

    [RelayCommand]
    private void Cancel() => Canceled?.Invoke(this, EventArgs.Empty);

    /// <summary>
    /// Imports the reviewed bundle. <paramref name="connect"/> is the button's choice for a new
    /// hub; a replaced one is left as it is now, which for the selected hub takes its profile and
    /// a connect, since the agent leaves it off.
    /// </summary>
    private async Task ImportAsync(bool connect)
    {
        if (_bundle is null)
        {
            return;
        }
        var profile = StartProfileIndex >= 0 && StartProfileIndex < Names.Profiles.Count
            ? Names.Profiles[StartProfileIndex]
            : Profile.Full;
        var connectNow = connect && IsFirst;
        if (IsReplace)
        {
            var now = Now();
            profile = now.Profile ?? profile;
            connectNow = now.Hubs.Any(hub =>
                hub.Id == _hub && hub.Selected && HubText.StateOf(hub) != HubState.Off);
        }
        var done = new ImportDone(IsAdd ? _hub : null, IsAdd && connect);
        ImportError = null;
        IsWorking = true;
        try
        {
            var response = await gateway.ImportBundleAsync(
                _bundle,
                profile,
                connectNow,
                IsAdd ? HubName.Trim() : null,
                CancellationToken.None);
            if (response.ResultCase == ImportBundleResponse.ResultOneofCase.Summary)
            {
                Imported?.Invoke(this, done);
                return;
            }
            var error = response.Error;
            var atTheFile = error?.Agent?.KindCase
                is AgentError.KindOneofCase.BundleForPhone
                or AgentError.KindOneofCase.BundleNotRecognized;
            var text = error is null ? ProductInfo.Fill(Strings.ErrorRefused) : Names.For(error);
            if (atTheFile)
            {
                Refuse(text);
            }
            else
            {
                ImportError = text;
            }
        }
        catch (AgentUnavailableException)
        {
            ImportError = ProductInfo.Fill(Strings.ErrorServiceNotRunning);
        }
        catch (AgentFaultException)
        {
            ImportError = ProductInfo.Fill(Strings.ErrorAgentFailure);
        }
        finally
        {
            IsWorking = false;
        }
    }

    private void Show(BundleSummary summary)
    {
        TakeHub(summary.Hub);
        Device = summary.Peer?.Name ?? "";
        Kind = Strings.KindNodeThisComputer;
        Address = summary.Peer?.Host?.Address ?? "";
        FileError = null;
        Step = FirstRunStep.Review;
    }

    /// <summary>Reads what the bundle does to the hubs already here.</summary>
    private void TakeHub(BundleHub? hub)
    {
        var now = Now();
        var selected = now.Hubs.FirstOrDefault(here => here.Selected);
        LimitNote = null;
        if (hub is null || selected is null)
        {
            ImportKind = ImportKind.First;
            return;
        }
        // The kind changes last: its change is what tells the views to read the names again.
        ImportKind = ImportKind.First;
        _hub = hub.Id;
        _selectedHub = selected.Name;
        if (now.Hubs.FirstOrDefault(here => here.Id == hub.Id) is { } replaced)
        {
            _hubName = replaced.Name;
            AddressNow = replaced.Address;
            ImportKind = ImportKind.Replace;
            return;
        }
        HubName = hub.Name;
        if (now.Max > 0 && now.Hubs.Count >= now.Max)
        {
            LimitNote = Names.Format(Strings.HubLimit, now.Max);
        }
        ImportKind = ImportKind.Add;
    }

    private void Refuse(string reason)
    {
        _bundle = null;
        TakeHub(null);
        FileError = reason;
        Step = FirstRunStep.FileError;
    }
}
