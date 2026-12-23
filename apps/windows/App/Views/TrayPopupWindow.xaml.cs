using System.Diagnostics;
using System.Runtime.InteropServices;
using CommunityToolkit.WinUI.Controls;
using GrouPN.Tray;
using GrouPN.ViewModels;
using GrouPN.ViewModels.Flyout;
using GrouPN.ViewModels.Status;
using Microsoft.UI;
using Microsoft.UI.System;
using Microsoft.UI.Windowing;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using Windows.Graphics;
using Windows.System;
using Windows.UI.ViewManagement;

namespace GrouPN.Views;

/// <summary>
/// The tray popup, a flyout like the shell's own and Allot's: it opens at the work area's tray
/// corner, its visible edge 12 px from the taskbar and the screen edges, by sliding out from
/// behind the taskbar on whichever edge that is, and slides back when it loses activation, on
/// Esc, or on a second click on the icon. With animations off it appears and disappears in
/// place. DWM draws its 1 px edge and round corners. It is kept out of the window switchers and
/// reused.
/// </summary>
public sealed partial class TrayPopupWindow : Window
{
    private static readonly TimeSpan SlideInDuration = TimeSpan.FromMilliseconds(250);
    private static readonly TimeSpan SlideOutDuration = TimeSpan.FromMilliseconds(167);

    // Used until the content has been laid out once and can be measured.
    private const double FallbackHeightDips = 440;
    // A click on the icon first deactivates the open popup, which closes it; that same click
    // must not open it again.
    private const long ReopenGuardMs = 300;
    // A larger gap between the visible frame and the client area is a passing state, not an
    // edge DWM keeps.
    private const int MaxClientShortfall = 8;
    // The edge as COLORREFs (0x00BBGGRR): token color.border.subtle, #dde1e4 light and #2e353b
    // dark. A DWM border takes no alpha.
    private const int LightEdge = 0x00E4E1DD;
    private const int DarkEdge = 0x003B352E;

    private readonly Action _openMain;
    private readonly Action _openHubs;
    private readonly IntPtr _hwnd;
    private readonly UISettings _settings = new();
    // Windows.UI.ViewManagement.AccessibilitySettings can't be activated unpackaged; this is
    // the Windows App SDK's own.
    private readonly ThemeSettings _theme;
    private TaskbarPlace _taskbar;
    private FrameInsets _insets;
    // Effective px the client area is shorter than the visible frame (DWM's edge).
    private double _clientShortfall;
    private bool _framed;
    private Guid _iconId;
    private long _closedAtMs;
    private bool _open;
    private int _generation;
    private Slide? _slide;

    public TrayPopupWindow(StatusViewModel status, Action openMain, Action openHubs)
    {
        ViewModel = status;
        _openMain = openMain;
        _openHubs = openHubs;
        InitializeComponent();
        _hwnd = Win32Interop.GetWindowFromWindowId(AppWindow.Id);
        Title = ProductInfo.Name;

        AppWindow.IsShownInSwitchers = false;
        if (AppWindow.Presenter is OverlappedPresenter presenter)
        {
            presenter.IsResizable = false;
            presenter.IsMaximizable = false;
            presenter.IsMinimizable = false;
            // Not topmost: the topmost taskbar must cover the popup while it slides out from
            // behind it. Active, it is above every other window anyway.
            presenter.IsAlwaysOnTop = false;
            presenter.SetBorderAndTitleBar(true, false);
        }

        var dispatcher = DispatcherQueue;
        _theme = ThemeSettings.CreateForWindowId(AppWindow.Id);
        _theme.Changed += (_, _) => dispatcher.TryEnqueue(ApplyBorderColor);
        Root.ActualThemeChanged += (_, _) => ApplyBorderColor();

        Activated += OnActivated;
        // The content is top-aligned, so its height is its measured height: it changes once the
        // first layout has run (the first measure sees empty bindings) and with the state (one
        // to three route lines). The popup follows it, once any slide has ended.
        Root.SizeChanged += (_, _) =>
        {
            if (_open && _slide is null)
            {
                MoveVisible(Target());
            }
        };
    }

    public StatusViewModel ViewModel { get; }

    /// <summary>
    /// Builds the window and its XAML off screen without showing or activating it, as Allot
    /// does, so the first open does not wait for them and measures content already laid out.
    /// </summary>
    public void Prewarm()
    {
        if (Root.IsLoaded)
        {
            return;
        }
        Root.Loaded += OnPrewarmLoaded;
        AppWindow.Move(new PointInt32(-32000, -32000));
        AppWindow.Show(activateWindow: false);
    }

    /// <summary>The tray icon's left click: opens the popup, or closes it.</summary>
    public void Toggle(Guid iconId)
    {
        if (_open)
        {
            Dismiss();
            return;
        }
        if (Environment.TickCount64 - _closedAtMs < ReopenGuardMs)
        {
            return;
        }
        _iconId = iconId;
        Open();
    }

    private void Open()
    {
        _open = true;
        var generation = ++_generation;
        if (!_framed)
        {
            ApplyDwmFrame();
            _framed = true;
        }
        _taskbar = Taskbar.Read();
        var target = Target();
        MoveVisible(target);
        var origin = _settings.AnimationsEnabled ? BehindTaskbar(target) : null;
        if (origin is { } start)
        {
            MoveVisible(start);
        }
        AppWindow.Show(true);
        Activate();
        Native.SetForegroundWindow(_hwnd);
        if (origin is { } from)
        {
            StartSlide(new Slide(
                from,
                target,
                Stopwatch.GetTimestamp(),
                generation,
                SlideInDuration,
                CubicBezier.Decelerate,
                Closes: false));
        }
    }

    private void Dismiss()
    {
        _open = false;
        _closedAtMs = Environment.TickCount64;
        var generation = ++_generation;
        var visible = VisibleBounds();
        if (_settings.AnimationsEnabled && BehindTaskbar(visible) is { } to)
        {
            StartSlide(new Slide(
                visible,
                to,
                Stopwatch.GetTimestamp(),
                generation,
                SlideOutDuration,
                CubicBezier.Accelerate,
                Closes: true));
            return;
        }
        StopSlide();
        AppWindow.Hide();
    }

    private void OnPrewarmLoaded(object sender, RoutedEventArgs args)
    {
        Root.Loaded -= OnPrewarmLoaded;
        if (!_open)
        {
            AppWindow.Hide();
        }
    }

    /// <summary>The visible tray-corner rectangle for the content's current height.</summary>
    private PixelRect Target()
    {
        // Content may have changed while hidden; lay it out before reading its height.
        Root.UpdateLayout();
        var content = Root.IsLoaded && Root.ActualHeight > 0
            ? Root.ActualHeight
            : FallbackHeightDips;
        int? iconY = Native.GetTrayIconRect(_iconId) is { } icon
            ? (icon.Top + icon.Bottom) / 2
            : null;
        return FlyoutPlacement.TrayCorner(
            _taskbar.WorkArea,
            _taskbar.Edge,
            _taskbar.Scale,
            content + _clientShortfall,
            iconY);
    }

    /// <summary>
    /// Where a slide starts or ends: just behind the taskbar's inner edge. Null when part of
    /// the popup would show on a monitor beyond the taskbar, so it appears in place instead.
    /// </summary>
    private PixelRect? BehindTaskbar(PixelRect target)
    {
        var origin = FlyoutPlacement.SlideOrigin(target, _taskbar.WorkArea, _taskbar.Edge);
        var overhang = FlyoutPlacement.Overhang(origin, _taskbar.Monitor, _taskbar.Edge);
        return overhang is { } part && Taskbar.IsOnAMonitor(part) ? null : origin;
    }

    /// <summary>
    /// Puts the visible edge exactly on <paramref name="target"/>. The window rectangle includes
    /// an invisible frame; its last known size is applied first, and a second move follows only
    /// when it changed.
    /// </summary>
    private void MoveVisible(PixelRect target)
    {
        if (AppWindow.IsVisible && VisibleBounds() == target)
        {
            return;
        }
        MoveWindow(_insets.Around(target));
        var actual = FrameInsets.Between(WindowBounds(), VisibleBounds());
        if (actual != _insets)
        {
            _insets = actual;
            MoveWindow(actual.Around(target));
        }
        CheckClient(target);
    }

    private void MoveWindow(PixelRect window) =>
        AppWindow.MoveAndResize(new RectInt32(window.X, window.Y, window.Width, window.Height));

    // DWM keeps a 1 px edge of the visible frame outside the client area, which would clip the
    // content by that much. The shortfall is added to the content height, and the popup placed
    // again when it changes.
    private void CheckClient(PixelRect target)
    {
        var missing = target.Height - AppWindow.ClientSize.Height;
        if (missing is < 0 or > MaxClientShortfall)
        {
            return;
        }
        var shortfall = missing / _taskbar.Scale;
        if (shortfall != _clientShortfall)
        {
            _clientShortfall = shortfall;
            DispatcherQueue.TryEnqueue(() =>
            {
                if (_open && _slide is null)
                {
                    MoveVisible(Target());
                }
            });
        }
    }

    private PixelRect WindowBounds() =>
        Native.GetWindowRect(_hwnd, out var rect) ? ToPixelRect(rect) : default;

    private PixelRect VisibleBounds()
    {
        var hr = Native.DwmGetWindowAttribute(
            _hwnd,
            Native.DwmwaExtendedFrameBounds,
            out var rect,
            Marshal.SizeOf<Native.Rect>());
        return hr == 0 ? ToPixelRect(rect) : WindowBounds();
    }

    private static PixelRect ToPixelRect(Native.Rect rect) =>
        new(rect.Left, rect.Top, rect.Right - rect.Left, rect.Bottom - rect.Top);

    private void ApplyDwmFrame()
    {
        var round = Native.DwmwcpRound;
        _ = Native.DwmSetWindowAttribute(
            _hwnd,
            Native.DwmwaWindowCornerPreference,
            ref round,
            sizeof(int));
        ApplyBorderColor();
    }

    /// <summary>
    /// DWM draws the popup's 1 px edge in the theme's subtle border color; a contrast theme
    /// keeps the system's frame color.
    /// </summary>
    private void ApplyBorderColor()
    {
        var color = _theme.HighContrast
            ? Native.DwmwaColorDefault
            : Root.ActualTheme == ElementTheme.Dark ? DarkEdge : LightEdge;
        _ = Native.DwmSetWindowAttribute(_hwnd, Native.DwmwaBorderColor, ref color, sizeof(int));
    }

    private void StartSlide(Slide slide)
    {
        StopSlide();
        _slide = slide;
        CompositionTarget.Rendering += OnSlideFrame;
    }

    private void StopSlide()
    {
        if (_slide is null)
        {
            return;
        }
        _slide = null;
        CompositionTarget.Rendering -= OnSlideFrame;
    }

    // Moves rather than resizes, so each frame is one cheap window move.
    private void OnSlideFrame(object? sender, object args)
    {
        if (_slide is not { } slide || slide.Generation != _generation)
        {
            StopSlide();
            return;
        }
        var progress = Stopwatch.GetElapsedTime(slide.StartedAt) / slide.Duration;
        var at = FlyoutPlacement.Between(slide.From, slide.To, slide.Curve.Ease(progress));
        AppWindow.Move(new PointInt32(at.X - _insets.Left, at.Y - _insets.Top));
        if (progress < 1)
        {
            return;
        }
        StopSlide();
        if (slide.Closes)
        {
            AppWindow.Hide();
        }
        else
        {
            // A height change during the slide waited for it to end.
            MoveVisible(Target());
        }
    }

    private void OnActivated(object sender, WindowActivatedEventArgs args)
    {
        if (args.WindowActivationState == WindowActivationState.Deactivated && _open)
        {
            Dismiss();
        }
    }

    private void OnOpenMainClick(object sender, RoutedEventArgs args)
    {
        Dismiss();
        _openMain();
    }

    private void OnManageHubsClick(object sender, RoutedEventArgs args)
    {
        Dismiss();
        _openHubs();
    }

    private void OnProfilePicked(object sender, SelectionChangedEventArgs args)
    {
        if (sender is Segmented picker)
        {
            ViewModel.PickProfileAt(picker.SelectedIndex);
        }
    }

    private void OnKeyDown(object sender, KeyRoutedEventArgs args)
    {
        if (args.Key == VirtualKey.Escape && _open)
        {
            args.Handled = true;
            Dismiss();
        }
    }

    /// <param name="From">The visible rectangle the slide starts at.</param>
    /// <param name="To">The visible rectangle it ends at.</param>
    /// <param name="StartedAt">The <see cref="Stopwatch"/> timestamp it started at.</param>
    /// <param name="Generation">The open or close it belongs to; the next one ends it.</param>
    /// <param name="Duration">How long it takes.</param>
    /// <param name="Curve">Its timing curve.</param>
    /// <param name="Closes">The window hides when it ends.</param>
    private sealed record Slide(
        PixelRect From,
        PixelRect To,
        long StartedAt,
        int Generation,
        TimeSpan Duration,
        CubicBezier Curve,
        bool Closes);
}
