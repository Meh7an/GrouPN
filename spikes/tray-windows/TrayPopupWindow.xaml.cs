using Microsoft.UI;
using Microsoft.UI.Windowing;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Input;
using Windows.Graphics;
using Windows.System;

namespace TraySpike;

/// <summary>
/// A small flyout-style window placed at the tray icon, like the shell's own quick settings. It
/// hides when it loses activation, and it is reused rather than recreated.
/// </summary>
public sealed partial class TrayPopupWindow : Window
{
    private const double WidthDips = 320;
    private const double HeightDips = 200;
    private const double GapDips = 8;
    // A click on the icon first deactivates the open popup, which hides it; that same click must
    // not open it again.
    private const long ReopenGuardMs = 300;

    private readonly SpikeState _state;
    private readonly Action _openMain;
    private readonly IntPtr _hwnd;
    private long _hiddenAtMs;
    private bool _rendering;

    public TrayPopupWindow(SpikeState state, Action openMain)
    {
        InitializeComponent();
        _state = state;
        _openMain = openMain;
        _hwnd = Win32Interop.GetWindowFromWindowId(AppWindow.Id);

        TitleText.Text = SpikeState.ProductName;
        OpenMainButton.Content = $"Open {SpikeState.ProductName}";
        Title = $"{SpikeState.ProductName} popup";

        AppWindow.IsShownInSwitchers = false;
        if (AppWindow.Presenter is OverlappedPresenter presenter)
        {
            presenter.IsResizable = false;
            presenter.IsMaximizable = false;
            presenter.IsMinimizable = false;
            presenter.IsAlwaysOnTop = true;
            presenter.SetBorderAndTitleBar(true, false);
        }

        Activated += OnActivated;
        state.Changed += (_, _) => Render();
        Render();
    }

    public void Toggle(Guid iconId)
    {
        if (AppWindow.IsVisible)
        {
            HidePopup();
            return;
        }
        if (Environment.TickCount64 - _hiddenAtMs < ReopenGuardMs)
        {
            return;
        }
        ShowAtTray(iconId);
    }

    private void ShowAtTray(Guid iconId)
    {
        var anchor = Native.GetTrayIconRect(iconId) ?? Native.CursorRect();
        var dpi = Native.DpiAt(anchor.TopCenter);
        var size = new Native.Size
        {
            Cx = Native.Scale(WidthDips, dpi),
            Cy = Native.Scale(HeightDips, dpi),
        };
        var placed = Native.PlacePopup(anchor, size, Native.Scale(GapDips, dpi));

        AppWindow.MoveAndResize(new RectInt32(placed.Left, placed.Top, size.Cx, size.Cy));
        AppWindow.Show(true);
        Activate();
        Native.SetForegroundWindow(_hwnd);
        FrontingProbe.CheckLater(DispatcherQueue, _hwnd, _state, _state.PopupFronting);
    }

    private void HidePopup()
    {
        _hiddenAtMs = Environment.TickCount64;
        AppWindow.Hide();
    }

    private void Render()
    {
        _rendering = true;
        StatusText.Text = _state.Summary;
        ConnectSwitch.IsOn = _state.Connected;
        _rendering = false;
    }

    private void OnActivated(object sender, WindowActivatedEventArgs args)
    {
        if (args.WindowActivationState == WindowActivationState.Deactivated && AppWindow.IsVisible)
        {
            HidePopup();
        }
    }

    private void OnConnectToggled(object sender, RoutedEventArgs e)
    {
        if (!_rendering)
        {
            _state.SetConnected(ConnectSwitch.IsOn);
        }
    }

    private void OnOpenMainClick(object sender, RoutedEventArgs e)
    {
        HidePopup();
        _openMain();
    }

    private void OnKeyDown(object sender, KeyRoutedEventArgs e)
    {
        if (e.Key == VirtualKey.Escape)
        {
            HidePopup();
        }
    }
}
