using GrouPN.ViewModels.Admin;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;

namespace GrouPN.Views;

public sealed partial class AdminPeerRowView : UserControl
{
    public static readonly DependencyProperty RowProperty = DependencyProperty.Register(
        nameof(Row),
        typeof(AdminPeerRow),
        typeof(AdminPeerRowView),
        new PropertyMetadata(null));

    public static readonly DependencyProperty IsBundleRowProperty = DependencyProperty.Register(
        nameof(IsBundleRow),
        typeof(bool),
        typeof(AdminPeerRowView),
        new PropertyMetadata(false));

    public AdminPeerRowView()
    {
        InitializeComponent();
    }

    public AdminPeerRow? Row
    {
        get => (AdminPeerRow?)GetValue(RowProperty);
        set => SetValue(RowProperty, value);
    }

    /// <summary>On the Bundles page the row shows only Save bundle.</summary>
    public bool IsBundleRow
    {
        get => (bool)GetValue(IsBundleRowProperty);
        set => SetValue(IsBundleRowProperty, value);
    }

    public static Visibility Unless(bool value) =>
        value ? Visibility.Collapsed : Visibility.Visible;

    /// <summary>A GrouPN phone's row also shows its bundle as a code.</summary>
    public static Visibility ShowsCode(AdminPeerRow? row) =>
        row is { GroupnApp: true } ? Visibility.Visible : Visibility.Collapsed;

    private async void OnShowCode(object sender, RoutedEventArgs args)
    {
        if (Row is { } row && Host() is { } host)
        {
            await host.ShowCodeAsync(row);
        }
    }

    /// <summary>Puts the focus on the row's menu button.</summary>
    internal void FocusMenu() => MenuButton.Focus(FocusState.Programmatic);

    private async void OnNames(object sender, RoutedEventArgs args)
    {
        if (Row is { } row && Host() is { } host)
        {
            await host.EditNamesAsync(row);
        }
    }

    private async void OnMove(object sender, RoutedEventArgs args)
    {
        if (Row is { } row && Host() is { } host)
        {
            await host.MoveAsync(row);
        }
    }

    private async void OnRevoke(object sender, RoutedEventArgs args)
    {
        if (Row is { } row && Host() is { } host)
        {
            await host.RevokeAsync(row);
        }
    }

    private void OnSaveBundle(object sender, RoutedEventArgs args)
    {
        if (Row is { } row && Host()?.Admin?.Peers is { } peers)
        {
            peers.SaveBundleCommand.Execute(row.Name);
        }
    }

    private IAdminPeersHost? Host() => Ancestors.Find<IAdminPeersHost>(this);
}
