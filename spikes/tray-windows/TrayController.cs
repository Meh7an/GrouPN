using H.NotifyIcon;
using Microsoft.UI;
using Microsoft.UI.Text;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using Windows.UI;

namespace TraySpike;

/// <summary>
/// Owns the notification-area icon and its context menu, and re-renders both whenever the
/// state changes. The menu deliberately uses every item kind (disabled, plain, checkmark, radio
/// in a submenu, separator) so the spike shows which ones each menu mode supports.
/// </summary>
public sealed class TrayController : IDisposable
{
    private static readonly Color ConnectedColor = Color.FromArgb(255, 0x10, 0x7C, 0x10);
    private static readonly Color DisconnectedColor = Color.FromArgb(255, 0x5F, 0x5F, 0x5F);

    private readonly SpikeState _state;
    private readonly TaskbarIcon _icon;
    private readonly MenuFlyoutItem _statusItem;
    private readonly MenuFlyoutItem _connectItem;
    private readonly ToggleMenuFlyoutItem _autoFlipItem;
    private readonly List<RadioMenuFlyoutItem> _profileItems = [];

    public TrayController(SpikeState state, Action onLeftClick, Action openMain, Action quit)
    {
        _state = state;

        _statusItem = new MenuFlyoutItem { IsEnabled = false };
        _connectItem = new MenuFlyoutItem { Command = new RelayCommand(state.ToggleConnected) };
        _autoFlipItem = new ToggleMenuFlyoutItem
        {
            Text = "Simulate state changes",
            Command = new RelayCommand(() => state.SetAutoFlip(!state.AutoFlip)),
        };

        var profileMenu = new MenuFlyoutSubItem { Text = "Profile" };
        foreach (var profile in SpikeState.Profiles)
        {
            var item = new RadioMenuFlyoutItem
            {
                Text = profile,
                GroupName = "profile",
                Command = new RelayCommand(() => state.SetProfile(profile)),
            };
            _profileItems.Add(item);
            profileMenu.Items.Add(item);
        }

        var menu = new MenuFlyout();
        menu.Items.Add(_statusItem);
        menu.Items.Add(_connectItem);
        menu.Items.Add(profileMenu);
        menu.Items.Add(_autoFlipItem);
        menu.Items.Add(new MenuFlyoutSeparator());
        menu.Items.Add(new MenuFlyoutItem
        {
            Text = $"Open {SpikeState.ProductName}",
            Command = new RelayCommand(openMain),
        });
        menu.Items.Add(new MenuFlyoutItem
        {
            Text = "Test notification",
            Command = new RelayCommand(ShowTestNotification),
        });
        menu.Items.Add(new MenuFlyoutItem { Text = "Quit", Command = new RelayCommand(quit) });

        _icon = new TaskbarIcon
        {
            ContextFlyout = menu,
            ContextMenuMode = ContextMenuMode.PopupMenu,
            NoLeftClickDelay = true,
            LeftClickCommand = new RelayCommand(onLeftClick),
        };
        Render();
        // Efficiency Mode is tied to the main window's visibility instead (WindowExtensions).
        _icon.ForceCreate(enablesEfficiencyMode: false);

        state.Changed += (_, _) => Render();
    }

    public Guid IconId => _icon.Id;

    public ContextMenuMode MenuMode
    {
        get => _icon.ContextMenuMode;
        set => _icon.ContextMenuMode = value;
    }

    public void Dispose() => _icon.Dispose();

    private void Render()
    {
        _icon.ToolTipText = $"{SpikeState.ProductName}: {_state.Summary}";
        _icon.IconSource = new GeneratedIconSource
        {
            Text = "G",
            FontWeight = FontWeights.Bold,
            Foreground = new SolidColorBrush(Colors.White),
            Background = new SolidColorBrush(_state.Connected ? ConnectedColor : DisconnectedColor),
        };

        _statusItem.Text = _state.Summary;
        _connectItem.Text = _state.Connected ? "Disconnect" : "Connect";
        _autoFlipItem.IsChecked = _state.AutoFlip;
        foreach (var item in _profileItems)
        {
            item.IsChecked = item.Text == _state.Profile;
        }
    }

    public void ShowTestNotification() =>
        _icon.ShowNotification(
            SpikeState.ProductName,
            $"{_state.Summary} at {DateTime.Now:HH:mm:ss}");
}
