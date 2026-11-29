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

    public static Visibility IsBundlePage(ShellPage page) =>
        page is ShellPage.FirstRun or ShellPage.Import ? Visibility.Visible : Visibility.Collapsed;

    protected override void OnNavigatedTo(NavigationEventArgs args)
    {
        // The context arrives before the page loads, which is when x:Bind first reads it.
        var context = (MainPageContext)args.Parameter;
        Shell = context.Shell;
        Quit = context.Quit;
        base.OnNavigatedTo(args);
    }

    private void OnShowStatus(KeyboardAccelerator sender, KeyboardAcceleratorInvokedEventArgs args)
    {
        if (Shell.IsSwitcherVisible)
        {
            StatusItem.IsSelected = true;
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
