using System.Windows.Input;
using GrouPN.ViewModels;
using H.NotifyIcon;
using Microsoft.UI;
using Microsoft.UI.Windowing;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Windows.Graphics;

namespace GrouPN;

/// <summary>
/// The main window: narrow and status-first, 400 wide and 760 tall. Only its height changes
/// (at least 560); the width stays 400 and it does not maximize (Mehran, M4.2). Closing it only
/// hides it, because the tray owns the app's lifetime and Quit is the one way out.
/// </summary>
public sealed partial class MainWindow : Window
{
    private const double WidthDips = 400;
    private const double HeightDips = 760;
    private const double MinHeightDips = 560;

    private readonly IntPtr _hwnd;
    // Held here so the delegate lives as long as the window that calls it.
    private readonly Native.SubclassProc _sessionEnding;
    private uint _limitsDpi;
    private bool _quitting;

    public MainWindow(ShellViewModel shell, ICommand quit)
    {
        InitializeComponent();
        _hwnd = Win32Interop.GetWindowFromWindowId(AppWindow.Id);

        Title = ProductInfo.Name;
        AppTitleBar.Title = ProductInfo.Name;
        ExtendsContentIntoTitleBar = true;
        SetTitleBar(AppTitleBar);
        AppWindow.SetIcon("Assets/AppIcon.ico");
        SizeToDesign();

        // A secondary page's Back is the title bar's own back button, where Windows puts it.
        AppTitleBar.IsBackButtonVisible = shell.IsBackVisible;
        AppTitleBar.BackRequested += (_, _) => shell.BackCommand.Execute(null);
        shell.PropertyChanged += (_, args) =>
        {
            if (args.PropertyName == nameof(ShellViewModel.IsBackVisible))
            {
                AppTitleBar.IsBackButtonVisible = shell.IsBackVisible;
            }
        };

        AppWindow.Closing += (_, args) =>
        {
            if (_quitting)
            {
                return;
            }
            args.Cancel = true;
            this.Hide(enableEfficiencyMode: true);
        };

        // Sign-out, shutdown and an installer's Restart Manager end the session; hiding as for
        // the close button would keep the app's files in use, so it quits instead. Restart
        // Manager asks with ENDSESSION_CLOSEAPP and follows with WM_ENDSESSION as not ending
        // when any window of the process said no, so its question is enough.
        _sessionEnding = (hwnd, message, wParam, lParam, _, _) =>
        {
            var closeApp = message == Native.WmQueryEndSession
                && ((long)lParam & Native.EndSessionCloseApp) != 0;
            var ending = message == Native.WmEndSession && wParam != IntPtr.Zero;
            if ((closeApp || ending) && !_quitting)
            {
                _quitting = true;
                DispatcherQueue.TryEnqueue(() => quit.Execute(null));
            }
            return Native.DefSubclassProc(hwnd, message, wParam, lParam);
        };
        Native.SetWindowSubclass(_hwnd, _sessionEnding, UIntPtr.Zero, UIntPtr.Zero);

        // When the focused control leaves the screen with its page or is turned off, XAML moves
        // focus up to the title bar; the page says where it belongs instead. Tab, the back
        // button and clicks are left alone.
        AppTitleBar.GettingFocus += (titleBar, args) =>
        {
            var displaced = args.OldFocusedElement switch
            {
                null => true,
                Control { IsEnabled: false } => true,
                UIElement old => !Views.Live.IsShown(old),
                _ => false,
            };
            if (!displaced
                || args.Direction != FocusNavigationDirection.None
                || RootFrame.Content is not MainPage page)
            {
                return;
            }
            if (page.FocusTarget() is { } now && args.TrySetNewFocusedElement(now))
            {
                args.Handled = true;
                return;
            }
            // The new page may not be in the tree yet; try once it is.
            DispatcherQueue.TryEnqueue(() =>
            {
                if (RootFrame.XamlRoot is { } root
                    && IsInTitleBar(FocusManager.GetFocusedElement(root) as DependencyObject)
                    && page.FocusTarget() is { } target)
                {
                    _ = FocusManager.TryFocusAsync(target, FocusState.Programmatic);
                }
            });
        };

        RootFrame.Navigate(typeof(MainPage), new MainPageContext(shell, quit));
        // The limits are pixels, so a move to a monitor with another scale needs them again.
        RootFrame.Loaded += (_, _) => RootFrame.XamlRoot.Changed += (_, _) => ApplySizeLimits();
    }

    public void ShowInFront()
    {
        this.Show(disableEfficiencyMode: true);
        Activate();
        Native.SetForegroundWindow(_hwnd);
    }

    public void CloseForQuit()
    {
        _quitting = true;
        Close();
    }

    private bool IsInTitleBar(DependencyObject? node)
    {
        while (node is not null && node != AppTitleBar)
        {
            node = Microsoft.UI.Xaml.Media.VisualTreeHelper.GetParent(node);
        }
        return node is not null;
    }

    private void SizeToDesign()
    {
        var dpi = Native.GetDpiForWindow(_hwnd);
        AppWindow.Resize(
            new SizeInt32(Native.Scale(WidthDips, dpi), Native.Scale(HeightDips, dpi)));
        if (AppWindow.Presenter is OverlappedPresenter presenter)
        {
            // Maximizing would change the width.
            presenter.IsMaximizable = false;
        }
        ApplySizeLimits();
    }

    /// <summary>
    /// Holds the width at 400 and the height at 560 or more, at this monitor's scale.
    /// </summary>
    private void ApplySizeLimits()
    {
        var dpi = Native.GetDpiForWindow(_hwnd);
        if (dpi == _limitsDpi || AppWindow.Presenter is not OverlappedPresenter presenter)
        {
            return;
        }
        _limitsDpi = dpi;
        var width = Native.Scale(WidthDips, dpi);
        presenter.PreferredMinimumWidth = width;
        presenter.PreferredMaximumWidth = width;
        presenter.PreferredMinimumHeight = Native.Scale(MinHeightDips, dpi);
    }
}
