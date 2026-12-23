using System.Globalization;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using GrouPN.Agent.V1;

namespace GrouPN.ViewModels.Admin;

/// <summary>
/// Admin's Server settings: the site REALITY borrows and the CDN fallback, read from the server
/// as they are now. Each change is signed and audited, and changes every device's transport, so
/// its dialog says what it does first. Turning the CDN fallback on or off leaves a root step on
/// the server, which the page shows with Copy until it is dismissed.
/// </summary>
public sealed partial class AdminSettingsViewModel : ObservableObject
{
    private readonly AdminSession _session;
    private readonly IClipboard _clipboard;

    public AdminSettingsViewModel(AdminSession session, IClipboard clipboard)
    {
        _session = session;
        _clipboard = clipboard;
    }

    /// <summary>The settings as last read; null before a read worked.</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(
        nameof(IsLoaded),
        nameof(Sni),
        nameof(IsCdnOn),
        nameof(CdnSetLabel),
        nameof(CdnSummary),
        nameof(CdnDetail),
        nameof(SniImpact),
        nameof(CanChange))]
    public partial ServerSettings? Settings { get; private set; }

    public bool IsLoaded => Settings is not null;

    public string Sni => Settings?.RealitySni ?? "";

    public bool IsCdnOn => Settings?.Cdn is not null;

    /// <summary>"Turn on…" while off, "Change…" while on.</summary>
    public string CdnSetLabel => IsCdnOn ? Strings.AdminCdnChange : Strings.AdminCdnTurnOn;

    /// <summary>"cdn.example.com", or "Off".</summary>
    public string CdnSummary => Settings?.Cdn is { } cdn ? cdn.Domain : Strings.AdminCdnOff;

    /// <summary>"Port 2053 · edge 198.51.100.7"; empty while off.</summary>
    public string CdnDetail
    {
        get
        {
            if (Settings?.Cdn is not { } cdn)
            {
                return "";
            }
            var port = Names.Format(
                Strings.AdminCdnPort,
                cdn.OriginPort.ToString(CultureInfo.CurrentCulture));
            return cdn.HasEdge
                ? string.Join(
                    Strings.LineSeparator,
                    port,
                    Names.Format(Strings.AdminCdnEdge, cdn.Edge))
                : port;
        }
    }

    /// <summary>What an SNI change does to devices, by whether the CDN can carry them.</summary>
    public string SniImpact => IsCdnOn ? Strings.AdminSniImpactCdn : Strings.AdminSniImpactNoCdn;

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(CanChange))]
    public partial bool IsLoading { get; private set; }

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(CanChange))]
    public partial bool IsBusy { get; private set; }

    public bool CanChange => IsLoaded && !IsLoading && !IsBusy;

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasError))]
    public partial string? Error { get; private set; }

    public bool HasError => Error is not null;

    /// <summary>What the last change did, such as "Changed the SNI to www.example.org".</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasNotice))]
    public partial string? Notice { get; private set; }

    public bool HasNotice => Notice is not null;

    /// <summary>The root command the server needs next; null when none is waiting.</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasRootStep))]
    public partial string? RootStep { get; private set; }

    public bool HasRootStep => RootStep is not null;

    /// <summary>Another hub was selected: forgets the settings of the one before.</summary>
    internal void Reset()
    {
        Settings = null;
        Notice = null;
        Error = null;
        RootStep = null;
    }

    /// <summary>Reads the settings from the server.</summary>
    [RelayCommand]
    public async Task LoadAsync()
    {
        if (IsLoading)
        {
            return;
        }
        IsLoading = true;
        try
        {
            var (settings, error) = await _session.ReadServerSettingsAsync();
            Error = error;
            if (settings is not null)
            {
                Settings = settings;
            }
        }
        finally
        {
            IsLoading = false;
        }
    }

    public SniForm NewSniForm() => new(Sni);

    public CdnForm NewCdnForm() => new(Settings?.Cdn);

    /// <summary>Changes the SNI; false with the reason on the form.</summary>
    public Task<bool> ChangeSniAsync(SniForm form) =>
        form.Sni is not { } sni
            ? Task.FromResult(false)
            : ChangeAsync(
                new AdminAction
                {
                    SetRealitySni = new AdminAction.Types.SetRealitySni { Sni = sni },
                },
                Names.Format(Strings.AdminSniChanged, sni),
                error => form.Error = error,
                busy => form.IsBusy = busy);

    /// <summary>Turns the CDN fallback on or changes it; false with the reason shown.</summary>
    public Task<bool> SetCdnAsync(CdnForm form) =>
        form.ToSettings() is not { } cdn
            ? Task.FromResult(false)
            : ChangeAsync(
                new AdminAction { SetCdn = new AdminAction.Types.SetCdn { Cdn = cdn } },
                Names.Format(
                    form.IsNew ? Strings.AdminCdnTurnedOn : Strings.AdminCdnChanged,
                    cdn.Domain),
                error => form.Error = error,
                busy => form.IsBusy = busy);

    /// <summary>Turns the CDN fallback off, once the user confirmed it.</summary>
    public Task<bool> TurnOffCdnAsync() =>
        ChangeAsync(
            new AdminAction { SetCdn = new AdminAction.Types.SetCdn() },
            Strings.AdminCdnTurnedOff,
            error => Error = error,
            _ => { });

    [RelayCommand]
    private void CopyRootStep()
    {
        if (RootStep is { } step)
        {
            _clipboard.SetText(step);
        }
    }

    [RelayCommand]
    private void DismissRootStep() => RootStep = null;

    private async Task<bool> ChangeAsync(
        AdminAction action,
        string notice,
        Action<string?> showError,
        Action<bool> showBusy)
    {
        if (!CanChange)
        {
            return false;
        }
        IsBusy = true;
        showBusy(true);
        showError(null);
        Notice = null;
        try
        {
            var result = await _session.RunAsync(action);
            if (!result.Succeeded)
            {
                showError(result.Error);
                return false;
            }
            Notice = notice;
            if (result.Outcome?.SettingsChanged is { HasRootStep: true } changed)
            {
                RootStep = changed.RootStep;
            }
        }
        finally
        {
            showBusy(false);
            IsBusy = false;
        }
        await LoadAsync();
        return true;
    }
}
