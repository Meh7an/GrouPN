using GrouPN.ViewModels.Local;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;

namespace GrouPN.Views;

/// <summary>The page that shows this device's services and opens their dialogs.</summary>
public interface ILocalServicesHost
{
    LocalServicesViewModel? Local { get; }

    /// <summary>Opens the edit dialog for <paramref name="row"/>; null opens Add.</summary>
    Task EditAsync(LocalServiceRow? row);
}

public sealed partial class LocalServiceRowView : UserControl
{
    public static readonly DependencyProperty RowProperty = DependencyProperty.Register(
        nameof(Row),
        typeof(LocalServiceRow),
        typeof(LocalServiceRowView),
        new PropertyMetadata(null));

    public LocalServiceRowView()
    {
        InitializeComponent();
    }

    public LocalServiceRow? Row
    {
        get => (LocalServiceRow?)GetValue(RowProperty);
        set => SetValue(RowProperty, value);
    }

    private async void OnToggled(object sender, RoutedEventArgs args)
    {
        // A new row sets the switch from its binding too; only a move away from it is a change.
        if (Row is { } row && Announce.IsOn != row.Announced && Host()?.Local is { } local)
        {
            await local.SetAnnouncedAsync(row, Announce.IsOn);
        }
    }

    private async void OnEdit(object sender, RoutedEventArgs args)
    {
        if (Row is { } row && Host() is { } host)
        {
            await host.EditAsync(row);
        }
    }

    private void OnRemove(object sender, RoutedEventArgs args)
    {
        if (Row is { } row && Host()?.Local is { } local)
        {
            local.RemoveCommand.Execute(row);
        }
    }

    /// <summary>
    /// The row sits in a data template, which cannot bind to its page, so the page is found up
    /// the tree, as service rows find theirs.
    /// </summary>
    private ILocalServicesHost? Host()
    {
        DependencyObject? node = this;
        while (node is not null and not ILocalServicesHost)
        {
            node = VisualTreeHelper.GetParent(node);
        }
        return node as ILocalServicesHost;
    }
}
