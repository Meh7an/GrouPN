using GrouPN.ViewModels.Admin;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;

namespace GrouPN.Views;

public sealed partial class AdminServiceRowView : UserControl
{
    public static readonly DependencyProperty RowProperty = DependencyProperty.Register(
        nameof(Row),
        typeof(AdminServiceRow),
        typeof(AdminServiceRowView),
        new PropertyMetadata(null));

    public AdminServiceRowView()
    {
        InitializeComponent();
    }

    public AdminServiceRow? Row
    {
        get => (AdminServiceRow?)GetValue(RowProperty);
        set => SetValue(RowProperty, value);
    }

    private async void OnEdit(object sender, RoutedEventArgs args)
    {
        if (Row is { } row && Host() is { } host)
        {
            await host.EditServiceAsync(row);
        }
    }

    private void OnRemove(object sender, RoutedEventArgs args)
    {
        if (Row is { } row && Host()?.Admin?.Services is { } services)
        {
            services.RemoveCommand.Execute(row);
        }
    }

    private IAdminPeersHost? Host() => Ancestors.Find<IAdminPeersHost>(this);
}
