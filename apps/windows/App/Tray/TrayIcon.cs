using System.ComponentModel;
using System.Windows.Input;
using CommunityToolkit.Mvvm.Input;
using GrouPN.Agent.V1;
using GrouPN.ViewModels;
using GrouPN.ViewModels.Hubs;
using GrouPN.ViewModels.Lan;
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
    private readonly HubsViewModel _hubs;
    private readonly LanViewModel _lan;
    private readonly TaskbarIcon _icon;
    private readonly MenuFlyout _menu = new();
    private readonly UISettings _settings = new();
    private readonly Microsoft.UI.Dispatching.DispatcherQueue _dispatcher;
    private readonly MenuFlyoutItem _stateLine = new() { IsEnabled = false };
    private readonly MenuFlyoutItem _heroItem;
    private readonly MenuFlyoutSubItem _hubMenu = new() { Text = Strings.HubsTitle };
    private readonly ICommand _selectHub;
    private readonly ICommand _switchHub;
    private readonly ICommand _manageHubs;
    private readonly MenuFlyoutSubItem _profileMenu;
    private readonly MenuFlyoutSubItem _exitMenu;
    private readonly List<(RadioMenuFlyoutItem Item, Profile Profile)> _profiles = [];
    private readonly List<(RadioMenuFlyoutItem Item, Exit Exit)> _exits = [];
    private readonly MenuFlyoutItem _copyItem;
    private readonly MenuFlyoutSubItem _peerMenu = new() { Text = Strings.MenuCopyPeerAddress };
    private readonly MenuFlyoutSubItem _nameMenu = new() { Text = Strings.MenuCopyPeerName };
    private readonly MenuFlyoutItem _allPeersItem;
    private readonly MenuFlyoutItem _quitItem;
    private DrawingIcon? _drawn;
    private (TrayMark Mark, int Size, bool Dark)? _drawnFor;

    public TrayIcon(
        StatusViewModel status,
        HubsViewModel hubs,
        LanViewModel lan,
        ICommand togglePopup,
        ICommand openMain,
        ICommand showAllPeers,
        ICommand manageHubs,
        ICommand quit)
    {
        _status = status;
        _hubs = hubs;
        _lan = lan;
        _selectHub = HubCommand(hub => hubs.SelectAsync(hub.Id));
        _switchHub = HubCommand(hub => hubs.SetConnectedAsync(hub.Id, connected: !hub.IsOn));
        _manageHubs = manageHubs;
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
        _allPeersItem = new MenuFlyoutItem { Command = showAllPeers };
        _quitItem = new MenuFlyoutItem { Command = quit };

        _menu.Items.Add(_stateLine);
        _menu.Items.Add(new MenuFlyoutSeparator());
        _menu.Items.Add(_heroItem);
        _menu.Items.Add(_profileMenu);
        _menu.Items.Add(_exitMenu);
        _menu.Items.Add(new MenuFlyoutSeparator());
        _menu.Items.Add(_copyItem);
        _menu.Items.Add(_peerMenu);
        _menu.Items.Add(new MenuFlyoutItem { Text = ProductText.Open, Command = openMain });
        _menu.Items.Add(new MenuFlyoutSeparator());
        _menu.Items.Add(_quitItem);

        _icon = new TaskbarIcon
        {
            ContextFlyout = _menu,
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
        hubs.PropertyChanged += OnHubsChanged;
        lan.TrayPeers.PropertyChanged += OnPeersChanged;
        RenderHubs();
        RenderPeers();
        // Fires on a theme change, such as the taskbar turning dark; off the UI thread.
        _settings.ColorValuesChanged += (_, _) => _dispatcher.TryEnqueue(Render);
    }

    /// <summary>The icon's id, which places the popup at it.</summary>
    public Guid Id => _icon.Id;

    public void Dispose()
    {
        _status.PropertyChanged -= OnStatusChanged;
        _hubs.PropertyChanged -= OnHubsChanged;
        _lan.TrayPeers.PropertyChanged -= OnPeersChanged;
        _icon.Dispose();
        _drawn?.Dispose();
    }

    private void OnStatusChanged(object? sender, PropertyChangedEventArgs args)
    {
        if (args.PropertyName == nameof(StatusViewModel.TrayHubs))
        {
            RenderHubs();
        }
        Render();
    }

    private void OnHubsChanged(object? sender, PropertyChangedEventArgs args)
    {
        if (args.PropertyName == nameof(HubsViewModel.CanAct))
        {
            RenderHubs();
        }
    }

    // A click flips an item's mark on its own; the hubs say where it belongs.
    private AsyncRelayCommand<TrayHub> HubCommand(Func<TrayHub, Task> change) =>
        new(async hub =>
        {
            await change(hub!);
            RenderHubs();
        });

    private void OnPeersChanged(object? sender, PropertyChangedEventArgs args) => RenderPeers();

    /// <summary>
    /// The Hubs submenu, on a device with several (design/screens/ScreenTrayHubs.dc.html):
    /// selecting and connecting are two groups, each under its own heading. Both use toggle
    /// items, as the native menu draws no mark for a radio item.
    /// </summary>
    private void RenderHubs()
    {
        var hubs = _status.TrayHubs;
        var listed = _menu.Items.Contains(_hubMenu);
        if (hubs.Count == 0)
        {
            if (listed)
            {
                _menu.Items.Remove(_hubMenu);
            }
            return;
        }
        if (!listed)
        {
            _menu.Items.Insert(_menu.Items.IndexOf(_heroItem) + 1, _hubMenu);
        }
        var items = _hubMenu.Items;
        items.Clear();
        items.Add(new MenuFlyoutItem { Text = Strings.MenuSelectedHub, IsEnabled = false });
        foreach (var hub in hubs)
        {
            items.Add(new ToggleMenuFlyoutItem
            {
                Text = hub.Name,
                IsChecked = hub.IsSelected,
                IsEnabled = _hubs.CanAct,
                Command = _selectHub,
                CommandParameter = hub,
            });
        }
        items.Add(new MenuFlyoutSeparator());
        items.Add(new MenuFlyoutItem { Text = Strings.MenuConnectedHubs, IsEnabled = false });
        foreach (var hub in hubs)
        {
            items.Add(new ToggleMenuFlyoutItem
            {
                Text = hub.Name,
                IsChecked = hub.IsOn,
                IsEnabled = _hubs.CanAct,
                Command = _switchHub,
                CommandParameter = hub,
            });
        }
        items.Add(new MenuFlyoutSeparator());
        items.Add(new MenuFlyoutItem { Text = Strings.MenuManageHubs, Command = _manageHubs });
    }

    /// <summary>
    /// The first ten peers under Copy peer address, and "All 14 peers…" after it when there are
    /// more. Items are added and removed rather than hidden, as the native menu is built from
    /// the flyout's items.
    /// </summary>
    private void RenderPeers()
    {
        var peers = _lan.TrayPeers;
        _peerMenu.Items.Clear();
        foreach (var peer in peers.Items)
        {
            _peerMenu.Items.Add(new MenuFlyoutItem
            {
                Text = peer.Label,
                Command = _lan.CopyAddressCommand,
                CommandParameter = peer.Address,
                IsEnabled = peer.CanCopy,
            });
        }
        _peerMenu.IsEnabled = peers.Items.Count > 0;
        var last = RenderNames(peers.PeerNames);
        var listed = _menu.Items.Contains(_allPeersItem);
        if (peers.HasMore && !listed)
        {
            _menu.Items.Insert(_menu.Items.IndexOf(last) + 1, _allPeersItem);
        }
        else if (!peers.HasMore && listed)
        {
            _menu.Items.Remove(_allPeersItem);
        }
        _allPeersItem.Text = peers.MoreLabel ?? "";
    }

    /// <summary>
    /// The names of the same peers under Copy peer name; the submenu is there only where names
    /// work. Returns the last of the peers' submenus.
    /// </summary>
    private MenuFlyoutSubItem RenderNames(IReadOnlyList<TrayName>? names)
    {
        var listed = _menu.Items.Contains(_nameMenu);
        if (names is null)
        {
            if (listed)
            {
                _menu.Items.Remove(_nameMenu);
            }
            return _peerMenu;
        }
        if (!listed)
        {
            _menu.Items.Insert(_menu.Items.IndexOf(_peerMenu) + 1, _nameMenu);
        }
        _nameMenu.Items.Clear();
        foreach (var peer in names)
        {
            _nameMenu.Items.Add(new MenuFlyoutItem
            {
                Text = peer.Label,
                Command = _lan.CopyNameCommand,
                CommandParameter = peer.Name,
            });
        }
        _nameMenu.IsEnabled = names.Count > 0;
        return _nameMenu;
    }

    private void Render()
    {
        _icon.ToolTipText = _status.Tooltip;
        _stateLine.Text = _status.TrayLine;
        _heroItem.Text = _status.TrayActionLabel;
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
