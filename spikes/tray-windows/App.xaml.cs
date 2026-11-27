using Microsoft.UI.Dispatching;
using Microsoft.UI.Xaml;

namespace TraySpike;

/// <summary>
/// Wires the tray icon, the popup and the main window to one state, and drives that state from a
/// thread-pool timer, the way the agent's status stream will arrive off the UI thread.
/// </summary>
public partial class App : Application
{
    private static readonly TimeSpan AutoFlipPeriod = TimeSpan.FromSeconds(8);

    private readonly SpikeState _state = new();
    private TrayController? _tray;
    private TrayPopupWindow? _popup;
    private MainWindow? _main;
    private Timer? _autoFlipTimer;

    public App()
    {
        InitializeComponent();
        // A tray app outlives its windows: only Quit ends it, not closing the last window.
        DispatcherShutdownMode = DispatcherShutdownMode.OnExplicitShutdown;
        UnhandledException += (_, e) =>
            CrashLog.Write("Application.UnhandledException", e.Exception);
        AppDomain.CurrentDomain.UnhandledException += (_, e) =>
            CrashLog.Write("AppDomain.UnhandledException", e.ExceptionObject);
    }

    protected override void OnLaunched(LaunchActivatedEventArgs args)
    {
        var dispatcher = DispatcherQueue.GetForCurrentThread();
        _tray = new TrayController(_state, TogglePopup, OpenMain, Quit);
        _popup = new TrayPopupWindow(_state, OpenMain);
        _main = new MainWindow(new SpikeContext(_state, _tray, Quit));
        _autoFlipTimer = new Timer(
            _ => dispatcher.TryEnqueue(_state.OnAutoFlipTick),
            null,
            AutoFlipPeriod,
            AutoFlipPeriod);
        OpenMain();
    }

    private void TogglePopup()
    {
        if (_popup is not null && _tray is not null)
        {
            _popup.Toggle(_tray.IconId);
        }
    }

    private void OpenMain() => _main?.ShowInFront();

    private void Quit()
    {
        _autoFlipTimer?.Dispose();
        _tray?.Dispose();
        _popup?.Close();
        _main?.CloseForQuit();
        Exit();
    }
}
