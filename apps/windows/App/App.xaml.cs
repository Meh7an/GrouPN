using System.Globalization;
using CommunityToolkit.Mvvm.Input;
using GrouPN.Tray;
using GrouPN.ViewModels;
using GrouPN.ViewModels.Admin;
using GrouPN.ViewModels.Agent;
using GrouPN.ViewModels.Diagnostics;
using GrouPN.ViewModels.Hubs;
using GrouPN.ViewModels.Lan;
using GrouPN.ViewModels.Rules;
using GrouPN.ViewModels.Settings;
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
    private const string TrayOption = "--tray";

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
        var picker = new FilePicker(() => _main!.AppWindow.Id, FilePicker.BundleExtension);
        var saver = new FileSaver(() => _main!.AppWindow.Id);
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
            saver,
            new WindowsClipboard(),
            TimeProvider.System);
        var rules = new RulesViewModel(
            _gateway,
            new FilePicker(() => _main!.AppWindow.Id, FilePicker.RulesExtension),
            saver,
            new AppCatalog(() => _main!.AppWindow.Id));
        var diagnostics = new DiagnosticsViewModel(
            _gateway,
            saver,
            TimeProvider.System,
            CultureInfo.CurrentCulture);
        var settings = new SettingsViewModel(
            _gateway,
            TimeProvider.System,
            CultureInfo.CurrentCulture,
            delay);
        var shell = new ShellViewModel(
            _gateway,
            status,
            new HubsViewModel(_gateway, new WindowsClipboard()),
            new FirstRunViewModel(_gateway, picker),
            lan,
            rules,
            admin,
            diagnostics,
            settings,
            delay);

        var quit = new RelayCommand(Quit);
        _main = new MainWindow(shell, quit);
        void OpenHubs()
        {
            // Execute alone would open the page over first run or while the service is away.
            if (shell.ShowHubsCommand.CanExecute(null))
            {
                shell.ShowHubsCommand.Execute(null);
            }
            OpenMain();
        }
        _popup = new TrayPopupWindow(status, OpenMain, OpenHubs);
        _popup.Prewarm();
        _tray = new TrayIcon(
            status,
            shell.Hubs,
            lan,
            new RelayCommand(TogglePopup),
            new RelayCommand(OpenMain),
            new RelayCommand(() =>
            {
                shell.ShowPeersCommand.Execute(null);
                OpenMain();
            }),
            new RelayCommand(OpenHubs),
            quit);
        // The tray menu lists the peers, so they are read while connected with no page shown.
        lan.SetBackground(true);

        Program.LaunchedAgain += (_, _) => dispatcher.TryEnqueue(OpenMain);
        _ = RunShellAsync(shell);
        // The agent reopens the app after an upgrade with --tray, and sign-in starts it so
        // (the installer's Run value): in the tray, no window.
        if (!Environment.GetCommandLineArgs().Contains(TrayOption))
        {
            OpenMain();
        }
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
