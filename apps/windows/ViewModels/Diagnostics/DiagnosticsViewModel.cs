using System.Globalization;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using Google.Protobuf;
using GrouPN.Agent.V1;
using GrouPN.ViewModels.Agent;

namespace GrouPN.ViewModels.Diagnostics;

/// <summary>
/// The Diagnostics page (More, then Diagnostics): the agent's health as a definition list that
/// follows the status stream, and Export diagnostics…, which saves the agent's redacted report
/// where the user picks.
/// </summary>
public sealed partial class DiagnosticsViewModel : ObservableObject
{
    private readonly IAgentGateway _gateway;
    private readonly IFileSaver _saver;
    private readonly DiagnosticsText _text;
    private AgentStatus? _status;

    public DiagnosticsViewModel(
        IAgentGateway gateway,
        IFileSaver saver,
        TimeProvider time,
        CultureInfo culture)
    {
        _gateway = gateway;
        _saver = saver;
        _text = new DiagnosticsText(time, culture);
    }

    /// <summary>"GrouPN for Windows 0.1.0", which the report's header names.</summary>
    public static string Client =>
        Names.Format(Strings.DiagnosticsClient, ProductInfo.Name, ProductInfo.Version);

    [ObservableProperty]
    public partial IReadOnlyList<DiagnosticsRow> Rows { get; private set; } = [];

    /// <summary>The old stealth-lan services' warning; null when none were found.</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasLegacyWarning))]
    public partial string? LegacyWarning { get; private set; }

    public bool HasLegacyWarning => LegacyWarning is not null;

    /// <summary>Why the last export failed; null when it did not.</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasError))]
    public partial string? Error { get; private set; }

    public bool HasError => Error is not null;

    /// <summary>"Diagnostics saved." after an export, announced.</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasNotice))]
    public partial string? Notice { get; private set; }

    public bool HasNotice => Notice is not null;

    [ObservableProperty]
    [NotifyCanExecuteChangedFor(nameof(ExportCommand))]
    public partial bool IsBusy { get; private set; }

    /// <summary>Takes a status from the agent's stream.</summary>
    public void Apply(AgentStatus status)
    {
        _status = status;
        Render();
    }

    /// <summary>The page opened: the last export's line goes; relative times are redone.</summary>
    public void Open()
    {
        Error = null;
        Notice = null;
        Render();
    }

    private bool CanExport() => !IsBusy;

    /// <summary>Asks the agent for its report and saves it as is where the user picks.</summary>
    [RelayCommand(CanExecute = nameof(CanExport))]
    private async Task ExportAsync()
    {
        IsBusy = true;
        Error = null;
        Notice = null;
        try
        {
            var response = await _gateway.ExportDiagnosticsAsync(Client, CancellationToken.None);
            if (response.Report is not { } report)
            {
                Error = Names.For(response.Error ?? new Error());
                return;
            }
            var file = new ExportedFile
            {
                Name = report.FileName,
                Content = ByteString.CopyFromUtf8(report.Text),
            };
            var saved = await _saver.SaveAsync([file]);
            if (saved == SaveResult.Saved)
            {
                Notice = Strings.DiagnosticsSaved;
            }
            else if (saved != SaveResult.Cancelled)
            {
                Error = Strings.ErrorDiagnosticsNotSaved;
            }
        }
        catch (AgentException)
        {
            Error = ProductInfo.Fill(Strings.ErrorUnavailable);
        }
        finally
        {
            IsBusy = false;
        }
    }

    private void Render()
    {
        if (_status is not { } status)
        {
            return;
        }
        Rows = _text.Rows(status);
        LegacyWarning = DiagnosticsText.LegacyWarning(status);
    }
}
