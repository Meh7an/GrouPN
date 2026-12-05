using GrouPN.ViewModels.Admin;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;

namespace GrouPN.Views;

public sealed partial class AdminServicesPeerRowView : UserControl
{
    public static readonly DependencyProperty RowProperty = DependencyProperty.Register(
        nameof(Row),
        typeof(AdminServicesPeerRow),
        typeof(AdminServicesPeerRowView),
        new PropertyMetadata(null));

    public AdminServicesPeerRowView()
    {
        InitializeComponent();
    }

    public AdminServicesPeerRow? Row
    {
        get => (AdminServicesPeerRow?)GetValue(RowProperty);
        set => SetValue(RowProperty, value);
    }

    private void OnOpen(object sender, RoutedEventArgs args)
    {
        if (Row is { } row && Ancestors.Find<IAdminPeersHost>(this)?.Admin is { } admin)
        {
            admin.OpenPeerServices(row);
        }
    }
}
