using GrouPN.ViewModels.Admin;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;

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

    /// <summary>
    /// The row sits in a data template, which cannot bind to its page, so the page is found up
    /// the tree, as service rows find theirs.
    /// </summary>
    private IAdminPeersHost? Host()
    {
        DependencyObject? node = this;
        while (node is not null and not IAdminPeersHost)
        {
            node = VisualTreeHelper.GetParent(node);
        }
        return node as IAdminPeersHost;
    }
}
