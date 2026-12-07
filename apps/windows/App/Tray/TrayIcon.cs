using System.ComponentModel;
using System.Windows.Input;
using GrouPN.Agent.V1;
using GrouPN.ViewModels;
using GrouPN.ViewModels.Status;
using H.NotifyIcon;
using Microsoft.UI.Xaml.Controls;
using Microsoft.Win32;
using Windows.UI.ViewManagement;
using DrawingIcon = System.Drawing.Icon;

namespace GrouPN.Tray;

/// <summary>
/// The notification-area icon: the mark, the tooltip, and the native right-click menu (M0.5:
/// PopupMenu mode; clicks arrive only through commands). It re-renders on every status change.
/// Every item here also lives in the main window.
/// </summary>
internal sealed class TrayIcon : IDisposable
{
    private const string PersonalizeKey =
        @"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";

    private readonly StatusViewModel _status;
    private readonly TaskbarIcon _icon;
    private readonly UISettings _settings = new();
    private readonly Microsoft.UI.Dispatching.DispatcherQueue _dispatcher;
    private readonly MenuFlyoutItem _stateLine = new() { IsEnabled = false };
    private readonly MenuFlyoutItem _heroItem;
    private readonly MenuFlyoutSubItem _profileMenu;
    private readonly MenuFlyoutSubItem _exitMenu;
    private readonly List<(RadioMenuFlyoutItem Item, Profile Profile)> _profiles = [];
    private readonly List<(RadioMenuFlyoutItem Item, Exit Exit)> _exits = [];
    private readonly MenuFlyoutItem _copyItem;
    private readonly MenuFlyoutItem _quitItem;
    private DrawingIcon? _drawn;
    private (TrayMark Mark, int Size, bool Dark)? _drawnFor;

    public TrayIcon(StatusViewModel status, ICommand togglePopup, ICommand openMain, ICommand quit)
    {
        _status = status;
        _dispatcher = Microsoft.UI.Dispatching.DispatcherQueue.GetForCurrentThread();

        _heroItem = new MenuFlyoutItem { Command = status.HeroCommand };
        _profileMenu = new MenuFlyoutSubItem { Text = Strings.MenuProfile };
        foreach (var profile in Names.Profiles)
        {
            var item = new RadioMenuFlyoutItem
            {
                Text = Names.For(profile),
                GroupName = "profile",
                Command = status.SelectProfileCommand,
                CommandParameter = profile,
            };
            _profiles.Add((item, profile));
            _profileMenu.Items.Add(item);
        }
        _exitMenu = new MenuFlyoutSubItem { Text = Strings.MenuExitRoute };
        foreach (var exit in Names.Exits)
        {
            var item = new RadioMenuFlyoutItem
            {
                GroupName = "exit",
                Command = status.SelectExitCommand,
                CommandParameter = exit,
            };
            _exits.Add((item, exit));
            _exitMenu.Items.Add(item);
        }
        _copyItem = new MenuFlyoutItem { Command = status.CopyAddressCommand };
        _quitItem = new MenuFlyoutItem { Command = quit };

        var menu = new MenuFlyout();
        menu.Items.Add(_stateLine);
        menu.Items.Add(new MenuFlyoutSeparator());
        menu.Items.Add(_heroItem);
        menu.Items.Add(_profileMenu);
        menu.Items.Add(_exitMenu);
        menu.Items.Add(new MenuFlyoutSeparator());
        menu.Items.Add(_copyItem);
        menu.Items.Add(new MenuFlyoutItem { Text = ProductText.Open, Command = openMain });
        menu.Items.Add(new MenuFlyoutSeparator());
        menu.Items.Add(_quitItem);

        _icon = new TaskbarIcon
        {
            ContextFlyout = menu,
            ContextMenuMode = ContextMenuMode.PopupMenu,
            NoLeftClickDelay = true,
            LeftClickCommand = togglePopup,
        };
        Render();
        // Windows 11 names an overflow icon for screen readers by the tooltip it was added with
        // and then the current one ("GrouPN: can't reach… GrouPN: connected…"), so it is added
        // with the product name alone.
        _icon.ToolTipText = ProductInfo.Name;
        // Efficiency Mode follows the main window's visibility instead (WindowExtensions).
        _icon.ForceCreate(enablesEfficiencyMode: false);
        _icon.ToolTipText = _status.Tooltip;

        status.PropertyChanged += OnStatusChanged;
        // Fires on a theme change, such as the taskbar turning dark; off the UI thread.
        _settings.ColorValuesChanged += (_, _) => _dispatcher.TryEnqueue(Render);
    }

    /// <summary>The icon's id, which places the popup at it.</summary>
    public Guid Id => _icon.Id;

    public void Dispose()
    {
        _status.PropertyChanged -= OnStatusChanged;
        _icon.Dispose();
        _drawn?.Dispose();
    }

    private void OnStatusChanged(object? sender, PropertyChangedEventArgs args) => Render();

    private void Render()
    {
        _icon.ToolTipText = _status.Tooltip;
        _stateLine.Text = _status.TrayLine;
        _heroItem.Text = _status.ActionLabel;
        _heroItem.IsEnabled = _status.HasProfile && _status.IsReachable;
        _profileMenu.IsEnabled = _status.CanSwitch;
        _exitMenu.IsEnabled = _status.CanSwitch;
        foreach (var (item, profile) in _profiles)
        {
            item.IsChecked = _status.HasProfile && Names.IndexOf(profile) == _status.ProfileIndex;
        }
        foreach (var (item, exit) in _exits)
        {
            item.Text = _status.ExitMenuLabel(exit);
            item.IsChecked = _status.HasProfile && exit == _status.Exit;
            item.IsEnabled = _status.Exits.Contains(exit);
        }
        _copyItem.Text = _status.CopyAddressMenuLabel;
        _copyItem.IsEnabled = _status.Address is not null;
        _quitItem.Text = _status.QuitLabel;
        RenderMark();
    }

    private void RenderMark()
    {
        var wanted = (_status.TrayMark, Native.SmallIconSize(), IsTaskbarDark());
        if (wanted == _drawnFor)
        {
            return;
        }
        var previous = _drawn;
        _drawn = TrayMarkRenderer.Render(wanted.TrayMark, wanted.Item2, wanted.Item3);
        _drawnFor = wanted;
        _icon.Icon = _drawn;
        previous?.Dispose();
    }

    /// <summary>
    /// The taskbar follows the system theme, which can differ from the apps' theme.
    /// </summary>
    private static bool IsTaskbarDark()
    {
        using var key = Registry.CurrentUser.OpenSubKey(PersonalizeKey);
        return key?.GetValue("SystemUsesLightTheme") is int light && light == 0;
    }
}
