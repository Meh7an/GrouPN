using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using GrouPN.Agent.V1;
using GrouPN.ViewModels.Agent;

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

/// <summary>
/// First run's single page (design S5): choose or drop the bundle, review what the agent read
/// from it, then import. The same page serves More, then Import bundle.
/// </summary>
public sealed partial class FirstRunViewModel(IAgentGateway gateway, IFilePicker picker)
    : ObservableObject
{
    /// <summary>The largest file taken as a bundle; real bundles are a few kilobytes.</summary>
    public const int MaxBundleBytes = PickedFile.MaxBytes;

    private byte[]? _bundle;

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

    /// <summary>Raised once a bundle is imported.</summary>
    public event EventHandler? Imported;

    /// <summary>Goes back to the empty page.</summary>
    public void Reset()
    {
        _bundle = null;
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

    private bool CanImport() => Step == FirstRunStep.Review && !IsWorking && _bundle is not null;

    [RelayCommand(CanExecute = nameof(CanImport))]
    private Task ImportAndConnectAsync() => ImportAsync(connect: true);

    [RelayCommand(CanExecute = nameof(CanImport))]
    private Task ImportOnlyAsync() => ImportAsync(connect: false);

    private async Task ImportAsync(bool connect)
    {
        if (_bundle is null)
        {
            return;
        }
        var profile = StartProfileIndex >= 0 && StartProfileIndex < Names.Profiles.Count
            ? Names.Profiles[StartProfileIndex]
            : Profile.Full;
        ImportError = null;
        IsWorking = true;
        try
        {
            var response = await gateway.ImportBundleAsync(
                _bundle,
                profile,
                connect,
                CancellationToken.None);
            if (response.ResultCase == ImportBundleResponse.ResultOneofCase.Summary)
            {
                Imported?.Invoke(this, EventArgs.Empty);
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
        Device = summary.Peer?.Name ?? "";
        Kind = Strings.KindNodeThisComputer;
        Address = summary.Peer?.Host?.Address ?? "";
        FileError = null;
        Step = FirstRunStep.Review;
    }

    private void Refuse(string reason)
    {
        _bundle = null;
        FileError = reason;
        Step = FirstRunStep.FileError;
    }
}
