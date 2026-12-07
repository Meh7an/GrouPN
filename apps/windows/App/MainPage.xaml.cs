using System.Windows.Input;
using GrouPN.ViewModels;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Navigation;

namespace GrouPN;

/// <summary>What the main window hands its page.</summary>
public sealed record MainPageContext(ShellViewModel Shell, ICommand Quit);

/// <summary>The main window's content.</summary>
public sealed partial class MainPage : Page
{
    public MainPage()
    {
        InitializeComponent();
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
        };
        base.OnNavigatedTo(args);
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
