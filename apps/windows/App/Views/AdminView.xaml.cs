using System.Windows.Input;
using GrouPN.ViewModels;
using GrouPN.ViewModels.Admin;
using GrouPN.ViewModels.Local;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;

namespace GrouPN.Views;

/// <summary>The page that shows admin's peer and service rows and opens their dialogs.</summary>
public interface IAdminPeersHost
{
    AdminViewModel? Admin { get; }

    /// <summary>Opens the dialog with the peer's names set by hand.</summary>
    Task EditNamesAsync(AdminPeerRow row);

    Task MoveAsync(AdminPeerRow row);

    Task RevokeAsync(AdminPeerRow row);

    /// <summary>Shows a GrouPN phone's bundle as a code until Done or two minutes.</summary>
    Task ShowCodeAsync(AdminPeerRow row);

    /// <summary>Opens the edit dialog for an open peer's service; null opens Add.</summary>
    Task EditServiceAsync(AdminServiceRow? row);
}

public sealed partial class AdminView : UserControl, IAdminPeersHost
{
    public static readonly DependencyProperty AdminProperty = DependencyProperty.Register(
        nameof(Admin),
        typeof(AdminViewModel),
        typeof(AdminView),
        new PropertyMetadata(null));

    public static readonly DependencyProperty ShowHubsProperty = DependencyProperty.Register(
        nameof(ShowHubs),
        typeof(ICommand),
        typeof(AdminView),
        new PropertyMetadata(null));

    public static readonly DependencyProperty KnowsNamesProperty = DependencyProperty.Register(
        nameof(KnowsNames),
        typeof(bool),
        typeof(AdminView),
        new PropertyMetadata(false));

    public AdminView()
    {
        InitializeComponent();
    }

    /// <summary>Whether the agent knows names of peers.</summary>
    public bool KnowsNames
    {
        get => (bool)GetValue(KnowsNamesProperty);
        set => SetValue(KnowsNamesProperty, value);
    }

    /// <summary>Change hub, which opens the Hubs page.</summary>
    public ICommand? ShowHubs
    {
        get => (ICommand?)GetValue(ShowHubsProperty);
        set => SetValue(ShowHubsProperty, value);
    }

    public AdminViewModel? Admin
    {
        get => (AdminViewModel?)GetValue(AdminProperty);
        set => SetValue(AdminProperty, value);
    }

    public static string UnlockIntro => ProductInfo.Fill(Strings.AdminUnlockIntro);

    /// <summary>
    /// Whether the section numbered <paramref name="index"/> shows; x:Bind takes numbers as
    /// arguments, not enum values.
    /// </summary>
    public static Visibility Shows(AdminSection section, int index) =>
        (int)section == index ? Visibility.Visible : Visibility.Collapsed;

    /// <summary>Only the areas' page, whose title names the hub, leads to the others.</summary>
    public static Visibility ShowsChangeHub(AdminSection section, bool hasHubName) =>
        section == AdminSection.Hub && hasHubName ? Visibility.Visible : Visibility.Collapsed;

    public static Visibility ShowsPeerList(AdminSection section) =>
        section is AdminSection.Peers or AdminSection.Bundles
            ? Visibility.Visible
            : Visibility.Collapsed;

    public static Visibility ShowsServices(AdminSection section) =>
        section is AdminSection.Services or AdminSection.PeerServices
            ? Visibility.Visible
            : Visibility.Collapsed;

    public static string FullNote => LocalServicesViewModel.FullNote;

    /// <summary>
    /// The line for a hub from before names set by hand, on Peers: with an agent that does not
    /// know names itself, nothing says which of the two is older.
    /// </summary>
    public static Visibility ShowsOldHub(AdminSection section, bool knowsNames, string note) =>
        section == AdminSection.Peers && knowsNames && note.Length > 0
            ? Visibility.Visible
            : Visibility.Collapsed;

    public async Task EditNamesAsync(AdminPeerRow row)
    {
        if (Admin?.Peers is not { CanChange: true } peers || peers.NewNamesForm(row) is not { } form)
        {
            return;
        }
        await new PeerNamesDialog(peers, form) { XamlRoot = XamlRoot }.ShowAsync();
        // The rows may have been drawn again since, so the peer's new menu button takes the focus.
        DispatcherQueue.TryEnqueue(() =>
        {
            PeerList.UpdateLayout();
            Ancestors.Below<AdminPeerRowView>(
                PeerList,
                view => view.Row?.Name == row.Name)?.FocusMenu();
        });
    }

    public async Task MoveAsync(AdminPeerRow row)
    {
        if (Admin?.Peers is not { CanChange: true } peers)
        {
            return;
        }
        var field = peers.NewMoveField(row);
        var dialog = new MovePeerDialog(peers, row, field) { XamlRoot = XamlRoot };
        await dialog.ShowAsync();
    }

    public async Task RevokeAsync(AdminPeerRow row)
    {
        if (Admin?.Peers is not { CanChange: true } peers)
        {
            return;
        }
        var body = new StackPanel { Spacing = 8 };
        body.Children.Add(Paragraph(row.RevokeBody));
        body.Children.Add(Paragraph(Strings.AdminSignsNote));
        var dialog = new ContentDialog
        {
            XamlRoot = XamlRoot,
            Style = (Style)Application.Current.Resources["DefaultContentDialogStyle"],
            Title = row.RevokeTitle,
            Content = body,
            PrimaryButtonText = row.RevokeButton,
            CloseButtonText = Strings.Cancel,
            // A destructive change is never the default; Enter cancels.
            DefaultButton = ContentDialogButton.Close,
        };
        if (await dialog.ShowAsync() == ContentDialogResult.Primary)
        {
            await peers.RevokeAsync(row);
        }
    }

    public async Task ShowCodeAsync(AdminPeerRow row)
    {
        if (Admin?.Peers is not { CanChange: true } peers
            || await peers.ShowCodeAsync(row.Name) is not { } code)
        {
            return;
        }
        var body = new StackPanel { Spacing = 12 };
        body.Children.Add(Paragraph(Strings.AdminCodeBody));
        body.Children.Add(CodeImage(code));
        var dialog = new ContentDialog
        {
            XamlRoot = XamlRoot,
            Style = (Style)Application.Current.Resources["DefaultContentDialogStyle"],
            Title = code.Title,
            Content = body,
            CloseButtonText = Strings.AdminCodeDone,
            DefaultButton = ContentDialogButton.Close,
        };
        var timer = new DispatcherTimer { Interval = BundleCode.ShownFor };
        timer.Tick += (_, _) =>
        {
            timer.Stop();
            dialog.Hide();
        };
        timer.Start();
        await dialog.ShowAsync();
        timer.Stop();
    }

    /// <summary>The code black on white whatever the theme, so any camera reads it.</summary>
    private static Border CodeImage(BundleCode code)
    {
        const double side = 320;
        var module = side / (code.Size + (2 * BundleCode.QuietZone));
        var dark = new GeometryGroup();
        for (var row = 0; row < code.Size; row++)
        {
            for (var column = 0; column < code.Size; column++)
            {
                if (code.IsDark(row, column))
                {
                    dark.Children.Add(new RectangleGeometry
                    {
                        Rect = new Windows.Foundation.Rect(
                            (column + BundleCode.QuietZone) * module,
                            (row + BundleCode.QuietZone) * module,
                            module,
                            module),
                    });
                }
            }
        }
        var image = new Border
        {
            Width = side,
            Height = side,
            HorizontalAlignment = HorizontalAlignment.Center,
            Background = new SolidColorBrush(Microsoft.UI.Colors.White),
            Child = new Microsoft.UI.Xaml.Shapes.Path
            {
                Data = dark,
                Fill = new SolidColorBrush(Microsoft.UI.Colors.Black),
            },
        };
        AutomationProperties.SetName(image, code.ImageName);
        return image;
    }

    public async Task EditServiceAsync(AdminServiceRow? row)
    {
        if (Admin?.Services is not { CanChange: true } services)
        {
            return;
        }
        var editor = services.CreateEditor(row);
        var dialog = new LocalServiceDialog(
            editor,
            edited => services.SaveEditorAsync(edited, row))
        {
            XamlRoot = XamlRoot,
        };
        await dialog.ShowAsync();
    }

    private static TextBlock Paragraph(string text) =>
        new()
        {
            Text = text,
            TextWrapping = TextWrapping.WrapWholeWords,
            Style = (Style)Application.Current.Resources["BodyTextBlockStyle"],
        };

    private void OnKeyPicked(object sender, SelectionChangedEventArgs args)
    {
        if (Admin is { } admin && sender is ListView list)
        {
            admin.SelectedKey = list.SelectedItem as AdminKeyRow;
        }
    }

    private void OnOpenPeers(object sender, RoutedEventArgs args) =>
        Admin?.OpenSectionCommand.Execute(AdminSection.Peers);

    private void OnOpenBundles(object sender, RoutedEventArgs args) =>
        Admin?.OpenSectionCommand.Execute(AdminSection.Bundles);

    private void OnOpenAudit(object sender, RoutedEventArgs args) =>
        Admin?.OpenSectionCommand.Execute(AdminSection.AuditLog);

    private void OnOpenServices(object sender, RoutedEventArgs args) =>
        Admin?.OpenSectionCommand.Execute(AdminSection.Services);

    private void OnOpenSettings(object sender, RoutedEventArgs args) =>
        Admin?.OpenSectionCommand.Execute(AdminSection.Settings);

    private async void OnAddService(object sender, RoutedEventArgs args) =>
        await EditServiceAsync(null);

    private async void OnChangeSni(object sender, RoutedEventArgs args)
    {
        if (Admin?.Settings is not { CanChange: true } settings)
        {
            return;
        }
        var dialog = new SniDialog(settings, settings.NewSniForm()) { XamlRoot = XamlRoot };
        await dialog.ShowAsync();
    }

    private async void OnSetCdn(object sender, RoutedEventArgs args)
    {
        if (Admin?.Settings is not { CanChange: true } settings)
        {
            return;
        }
        var dialog = new CdnDialog(settings, settings.NewCdnForm()) { XamlRoot = XamlRoot };
        await dialog.ShowAsync();
    }

    private async void OnTurnOffCdn(object sender, RoutedEventArgs args)
    {
        if (Admin?.Settings is not { CanChange: true } settings)
        {
            return;
        }
        var body = new StackPanel { Spacing = 8 };
        body.Children.Add(Paragraph(Strings.AdminCdnOffBody));
        body.Children.Add(Paragraph(Strings.AdminSignsNote));
        var dialog = new ContentDialog
        {
            XamlRoot = XamlRoot,
            Style = (Style)Application.Current.Resources["DefaultContentDialogStyle"],
            Title = Strings.AdminCdnOffTitle,
            Content = body,
            PrimaryButtonText = Strings.AdminCdnOffButton,
            CloseButtonText = Strings.Cancel,
            DefaultButton = ContentDialogButton.Close,
        };
        if (await dialog.ShowAsync() == ContentDialogResult.Primary)
        {
            await settings.TurnOffCdnAsync();
        }
    }

    private async void OnAdd(object sender, RoutedEventArgs args)
    {
        if (Admin?.Peers is not { CanChange: true } peers)
        {
            return;
        }
        var dialog = new AddPeerDialog(peers, peers.NewAddForm()) { XamlRoot = XamlRoot };
        await dialog.ShowAsync();
    }

    private void OnSaveAddedBundle(object sender, RoutedEventArgs args)
    {
        if (Admin?.Peers is { Added: { } name } peers)
        {
            peers.SaveBundleCommand.Execute(name);
        }
    }
}
