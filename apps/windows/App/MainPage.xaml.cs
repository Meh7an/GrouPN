using System.Windows.Input;
using GrouPN.ViewModels;
using GrouPN.Views;
using Microsoft.UI.Dispatching;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation.Peers;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using Microsoft.UI.Xaml.Navigation;
using Windows.UI.ViewManagement;

namespace GrouPN;

/// <summary>What the main window hands its page.</summary>
public sealed record MainPageContext(ShellViewModel Shell, ICommand Quit);

/// <summary>The main window's content.</summary>
public sealed partial class MainPage : Page
{
    private readonly UISettings _settings = new();
    private ShellPage _page;
    private DependencyObject? _opener;
    private DependencyObject? _returnTo;
    private Thickness? _itemPadding;

    public MainPage()
    {
        InitializeComponent();
        Loaded += (_, _) => FitSwitcher();
        var dispatcher = DispatcherQueue;
        _settings.TextScaleFactorChanged += (_, _) => dispatcher.TryEnqueue(FitSwitcher);
    }

    public ShellViewModel Shell { get; private set; } = null!;

    public ICommand Quit { get; private set; } = null!;

    /// <summary>
    /// Whether <paramref name="page"/> is the page numbered <paramref name="index"/>; x:Bind
    /// takes numbers as arguments, not enum values.
    /// </summary>
    public static Visibility Is(ShellPage page, int index) =>
        (int)page == index ? Visibility.Visible : Visibility.Collapsed;

    public static bool Not(bool value) => !value;

    public static Visibility IsBundlePage(ShellPage page) =>
        page is ShellPage.FirstRun or ShellPage.Import ? Visibility.Visible : Visibility.Collapsed;

    /// <summary>Whether the main page shows the view numbered <paramref name="index"/>.</summary>
    public static Visibility IsView(ShellPage page, ShellView view, int index) =>
        page == ShellPage.Main && (int)view == index ? Visibility.Visible : Visibility.Collapsed;

    protected override void OnNavigatedTo(NavigationEventArgs args)
    {
        // The context arrives before the page loads, which is when x:Bind first reads it.
        var context = (MainPageContext)args.Parameter;
        Shell = context.Shell;
        Quit = context.Quit;
        // Status's Edit rules changes the view from the shell, so the switcher follows it.
        Shell.PropertyChanged += (_, changed) =>
        {
            if (changed.PropertyName == nameof(ShellViewModel.View))
            {
                ItemFor(Shell.View).IsSelected = true;
            }
            else if (changed.PropertyName == nameof(ShellViewModel.Page))
            {
                OnPageChanged();
            }
        };
        // Hidden in the tray, the window stays quiet; the popup, when open, speaks for itself.
        Shell.Announced += (_, text) =>
        {
            if (XamlRoot is { IsHostVisible: true })
            {
                Live.Announce(this, text, "GrouPNState", important: true);
            }
        };
        Shell.HubSwitched += (_, _) => CloseHubDialogs();
        _page = Shell.Page;
        base.OnNavigatedTo(args);
    }

    /// <summary>
    /// Closes the open dialog once another hub is selected: its exits, addresses and peers are
    /// the hub's before. A rule form and a hub's rename belong to no selected hub and stay.
    /// </summary>
    private void CloseHubDialogs()
    {
        if (XamlRoot is null)
        {
            return;
        }
        foreach (var popup in VisualTreeHelper.GetOpenPopupsForXamlRoot(XamlRoot))
        {
            if (popup.Child is ContentDialog dialog
                && dialog is not (RuleDialog or AppPickerDialog or RuleImportDialog
                    or RenameHubDialog))
            {
                dialog.Hide();
            }
        }
    }

    /// <summary>
    /// Where focus goes when the control that had it left the screen with its page or state:
    /// back to the control that opened a secondary page when its views return, else the
    /// current view's switcher item, or on any other page its first control. The title bar
    /// would otherwise take it.
    /// </summary>
    public DependencyObject? FocusTarget()
    {
        var origin = _returnTo;
        _returnTo = null;
        if (Shell.Page != ShellPage.Main)
        {
            return FocusManager.FindFirstFocusableElement(this);
        }
        return origin is Control { IsEnabled: true } control && Live.IsShown(control)
            ? control
            : ItemFor(Shell.View);
    }

    /// <summary>
    /// The four view names and More fit the 400 px window up to Windows' largest Text size only
    /// with narrower item padding there.
    /// </summary>
    private void FitSwitcher()
    {
        _itemPadding ??= StatusItem.Padding;
        var padding = _itemPadding.Value;
        if (TextScale.IsLarge(_settings))
        {
            padding = new Thickness(4, padding.Top, 4, padding.Bottom);
        }
        foreach (var item in new[] { StatusItem, PeersItem, ServicesItem, RulesItem })
        {
            item.Padding = padding;
        }
    }

    /// <summary>
    /// A peer of its own, which a Page lacks, so the page's announcements have a source a
    /// screen reader hears.
    /// </summary>
    protected override AutomationPeer OnCreateAutomationPeer() =>
        new FrameworkElementAutomationPeer(this);

    private void OnPageChanged()
    {
        // At start focus is still on the title bar, where XAML put it while the page had
        // nothing to focus; in an inactive window it can stay on a control the page change hid.
        DispatcherQueue.TryEnqueue(DispatcherQueuePriority.Low, () =>
        {
            var focused = XamlRoot is null ? null : FocusManager.GetFocusedElement(XamlRoot);
            var lost = focused switch
            {
                null or TitleBar => true,
                UIElement element => !Live.IsShown(element),
                _ => false,
            };
            if (XamlRoot is not null && lost && FocusTarget() is { } target)
            {
                _ = FocusManager.TryFocusAsync(target, FocusState.Programmatic);
            }
        });
        var from = _page;
        _page = Shell.Page;
        if (from == ShellPage.Main && Shell.IsBackVisible && XamlRoot is not null)
        {
            // Focus is still on the control that opened the page; a More menu item hands
            // back to More.
            var focused = FocusManager.GetFocusedElement(XamlRoot);
            _opener = focused is MenuFlyoutItem ? MoreButton : focused as DependencyObject;
            _returnTo = null;
            return;
        }
        _returnTo = Shell.Page == ShellPage.Main ? _opener : null;
        _opener = null;
    }

    private void OnShowStatus(
        KeyboardAccelerator sender,
        KeyboardAcceleratorInvokedEventArgs args) =>
        Select(StatusItem, args);

    private void OnShowPeers(
        KeyboardAccelerator sender,
        KeyboardAcceleratorInvokedEventArgs args) =>
        Select(PeersItem, args);

    private void OnShowServices(
        KeyboardAccelerator sender,
        KeyboardAcceleratorInvokedEventArgs args) =>
        Select(ServicesItem, args);

    private void OnShowRules(
        KeyboardAccelerator sender,
        KeyboardAcceleratorInvokedEventArgs args) =>
        Select(RulesItem, args);

    private SelectorBarItem ItemFor(ShellView view) =>
        view switch
        {
            ShellView.Peers => PeersItem,
            ShellView.Services => ServicesItem,
            ShellView.Rules => RulesItem,
            _ => StatusItem,
        };

    private void Select(SelectorBarItem item, KeyboardAcceleratorInvokedEventArgs args)
    {
        if (Shell.IsSwitcherVisible)
        {
            item.IsSelected = true;
            args.Handled = true;
        }
    }

    private void OnViewPicked(SelectorBar sender, SelectorBarSelectionChangedEventArgs args)
    {
        var view = sender.SelectedItem == PeersItem ? ShellView.Peers
            : sender.SelectedItem == ServicesItem ? ShellView.Services
            : sender.SelectedItem == RulesItem ? ShellView.Rules
            : ShellView.Status;
        Shell.ShowView(view);
    }

    private void OnRefresh(KeyboardAccelerator sender, KeyboardAcceleratorInvokedEventArgs args)
    {
        if (Shell.Page == ShellPage.LocalServices)
        {
            Shell.Local.LoadCommand.Execute(null);
            args.Handled = true;
            return;
        }
        if (Shell.Page == ShellPage.Admin)
        {
            Shell.Admin.Refresh();
            args.Handled = true;
            return;
        }
        if (Shell.Page == ShellPage.Settings)
        {
            Shell.Settings.RefreshCommand.Execute(null);
            args.Handled = true;
            return;
        }
        if (Shell.Page == ShellPage.Main && Shell.View == ShellView.Rules)
        {
            Shell.Rules.LoadCommand.Execute(null);
            args.Handled = true;
            return;
        }
        var lanShown = Shell.Page == ShellPage.PeerDetail
            || (Shell.Page == ShellPage.Main
                && Shell.View is ShellView.Peers or ShellView.Services);
        if (lanShown)
        {
            Shell.Lan.RefreshCommand.Execute(null);
            args.Handled = true;
        }
    }

    private void OnBack(KeyboardAccelerator sender, KeyboardAcceleratorInvokedEventArgs args)
    {
        if (Shell.IsBackVisible)
        {
            Shell.BackCommand.Execute(null);
            args.Handled = true;
        }
    }

    private void OnCopyAddress(KeyboardAccelerator sender, KeyboardAcceleratorInvokedEventArgs args)
    {
        if (Shell.Status.CopyAddressCommand.CanExecute(null))
        {
            Shell.Status.CopyAddressCommand.Execute(null);
            args.Handled = true;
        }
    }
}
