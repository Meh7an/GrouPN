using System.Reflection;
using H.NotifyIcon;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Navigation;
using Microsoft.Windows.ApplicationModel.WindowsAppRuntime;

namespace TraySpike;

/// <summary>
/// The main window's content: the simulated state, the menu-mode switch, the fronting counts
/// and the facts the spike records (packaging, library and runtime versions).
/// </summary>
public sealed partial class MainPage : Page
{
    private SpikeContext? _context;
    private bool _rendering;

    public MainPage()
    {
        InitializeComponent();
    }

    protected override void OnNavigatedTo(NavigationEventArgs e)
    {
        base.OnNavigatedTo(e);
        if (e.Parameter is not SpikeContext context)
        {
            return;
        }
        _context = context;

        _rendering = true;
        // ActiveWindow is left out: it shows the menu with FlyoutBase.ShowAt on the icon, which
        // is in no window's tree, so it always throws (no XamlRoot) and kills the app.
        MenuModeBox.ItemsSource = new[] { ContextMenuMode.PopupMenu, ContextMenuMode.SecondWindow }
            .Select(mode => mode.ToString())
            .ToList();
        MenuModeBox.SelectedItem = context.Tray.MenuMode.ToString();
        _rendering = false;

        EnvironmentText.Text = DescribeEnvironment(context);
        context.State.Changed += (_, _) => Render();
        Render();
    }

    private void Render()
    {
        if (_context is null)
        {
            return;
        }
        var state = _context.State;
        _rendering = true;
        StatusText.Text = state.Summary;
        ConnectButton.Content = state.Connected ? "Disconnect" : "Connect";
        AutoFlipSwitch.IsOn = state.AutoFlip;
        FrontingText.Text =
            $"Menu mode in use: {_context.Tray.MenuMode}. "
            + $"Main window in front: {state.MainFronting}. "
            + $"Popup in front: {state.PopupFronting}. "
            + $"Background state changes: {state.AutoFlips}.";
        _rendering = false;
    }

    private static string DescribeEnvironment(SpikeContext context)
    {
        var notifyIcon = typeof(TaskbarIcon).Assembly
            .GetCustomAttribute<AssemblyInformationalVersionAttribute>()?.InformationalVersion;
        string[] lines =
        [
            $"Package: {Native.PackageFullName() ?? "none (unpackaged)"}",
            $"H.NotifyIcon.WinUI: {notifyIcon ?? "unknown"}",
            $"Windows App SDK runtime: {RuntimeInfo.AsString}",
            $".NET: {Environment.Version}; OS: {Environment.OSVersion.Version}",
            $"Process: {Environment.ProcessPath}",
            $"Tray icon id: {context.Tray.IconId}",
        ];
        return string.Join(Environment.NewLine, lines);
    }

    private void OnConnectClick(object sender, RoutedEventArgs e) =>
        _context?.State.ToggleConnected();

    private void OnAutoFlipToggled(object sender, RoutedEventArgs e)
    {
        if (!_rendering)
        {
            _context?.State.SetAutoFlip(AutoFlipSwitch.IsOn);
        }
    }

    // Only a change the user makes may switch the mode: RadioButtons raised a late
    // SelectionChanged at startup that silently switched the icon to ActiveWindow.
    private void OnMenuModeChanged(object sender, SelectionChangedEventArgs e)
    {
        if (_rendering
            || _context is null
            || e.RemovedItems.Count == 0
            || MenuModeBox.SelectedItem is not string name)
        {
            return;
        }
        _context.Tray.MenuMode = Enum.Parse<ContextMenuMode>(name);
        Console.Error.WriteLine($"menu mode: {_context.Tray.MenuMode}");
        Render();
    }

    private void OnNotifyClick(object sender, RoutedEventArgs e) =>
        _context?.Tray.ShowTestNotification();

    private void OnQuitClick(object sender, RoutedEventArgs e) => _context?.Quit();
}
