using System.Globalization;
using CommunityToolkit.Mvvm.Input;
using GrouPN.Tray;
using GrouPN.ViewModels;
using GrouPN.ViewModels.Admin;
using GrouPN.ViewModels.Agent;
using GrouPN.ViewModels.Lan;
using GrouPN.ViewModels.Status;
using GrouPN.Views;
using Microsoft.UI.Dispatching;
using Microsoft.UI.Xaml;

namespace GrouPN;

/// <summary>
/// Builds the app from its parts: the agent on its pipe, the view models, the main window, the
/// tray icon and its popup. The tray owns the app's lifetime; only Quit ends it, and quitting
/// leaves the VPN and the rules as they are.
/// </summary>
public partial class App : Application
{
    private readonly CancellationTokenSource _stop = new();
    private PipeAgentGateway? _gateway;
    private MainWindow? _main;
    private TrayPopupWindow? _popup;
    private TrayIcon? _tray;

    public App()
    {
        InitializeComponent();
        DispatcherShutdownMode = DispatcherShutdownMode.OnExplicitShutdown;
        UnhandledException += (_, args) =>
            CrashLog.Write("Application.UnhandledException", args.Exception);
        AppDomain.CurrentDomain.UnhandledException += (_, args) =>
            CrashLog.Write("AppDomain.UnhandledException", args.ExceptionObject);
        TaskScheduler.UnobservedTaskException += (_, args) =>
            CrashLog.Write("TaskScheduler.UnobservedTaskException", args.Exception);
    }

    protected override void OnLaunched(LaunchActivatedEventArgs args)
    {
        var dispatcher = DispatcherQueue.GetForCurrentThread();
        var pipe = AgentPipe.Resolve(
            Environment.GetCommandLineArgs().Skip(1).ToList(),
            Environment.GetEnvironmentVariable);
        _gateway = new PipeAgentGateway(pipe);
        Delay delay = Task.Delay;

        var status = new StatusViewModel(
            _gateway,
            new WindowsClipboard(),
            TimeProvider.System,
            CultureInfo.CurrentCulture,
            delay);
        var picker = new BundlePicker(() => _main!.AppWindow.Id);
        var lan = new LanViewModel(
            _gateway,
            new WindowsClipboard(),
            new WindowsLauncher(),
            TimeProvider.System,
            CultureInfo.CurrentCulture,
            delay);
        var admin = new AdminViewModel(
            _gateway,
            SshAgentClient.ForWindowsPipe(),
            new BundleSaver(() => _main!.AppWindow.Id),
            new WindowsClipboard(),
            TimeProvider.System);
        var shell = new ShellViewModel(
            _gateway,
            status,
            new FirstRunViewModel(_gateway, picker),
            lan,
            admin,
            delay);

        var quit = new RelayCommand(Quit);
        _main = new MainWindow(shell, quit);
        _popup = new TrayPopupWindow(status, OpenMain);
        _popup.Prewarm();
        _tray = new TrayIcon(
            status,
            new RelayCommand(TogglePopup),
            new RelayCommand(OpenMain),
            quit);

        Program.LaunchedAgain += (_, _) => dispatcher.TryEnqueue(OpenMain);
        _ = RunShellAsync(shell);
        OpenMain();
    }

    private async Task RunShellAsync(ShellViewModel shell)
    {
        try
        {
            await shell.RunAsync(_stop.Token);
        }
        catch (Exception error)
        {
            CrashLog.Write("ShellViewModel.RunAsync", error);
        }
    }

    private void TogglePopup()
    {
        if (_popup is not null && _tray is not null)
        {
            _popup.Toggle(_tray.Id);
        }
    }

    private void OpenMain() => _main?.ShowInFront();

    private void Quit()
    {
        _stop.Cancel();
        _tray?.Dispose();
        _popup?.Close();
        _main?.CloseForQuit();
        _gateway?.Dispose();
        Exit();
    }
}
