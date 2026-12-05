using CommunityToolkit.Mvvm.Input;
using GrouPN.ViewModels.Lan;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;

namespace GrouPN.Views;

/// <summary>A page that shows service rows and holds the lists their actions use.</summary>
public interface ILanHost
{
    LanViewModel? Lan { get; }
}

public sealed partial class ServiceRowView : UserControl
{
    public static readonly DependencyProperty RowProperty = DependencyProperty.Register(
        nameof(Row),
        typeof(ServiceRow),
        typeof(ServiceRowView),
        new PropertyMetadata(null));

    public ServiceRowView()
    {
        InitializeComponent();
    }

    public ServiceRow? Row
    {
        get => (ServiceRow?)GetValue(RowProperty);
        set => SetValue(RowProperty, value);
    }

    private void OnAction(object sender, RoutedEventArgs args) =>
        Run(lan => lan.ServiceActionCommand);

    private void OnCopy(object sender, RoutedEventArgs args) =>
        Run(lan => lan.CopyServiceCommand);

    private void OnOpen(object sender, RoutedEventArgs args) =>
        Run(lan => lan.OpenServiceCommand);

    /// <summary>
    /// Runs one of the lists' commands on this row. The row sits in a data template, which
    /// cannot bind to its page, so the command comes from the nearest page that hosts rows.
    /// </summary>
    private void Run(Func<LanViewModel, IAsyncRelayCommand<ServiceRow>> command)
    {
        if (Row is not { } row || Host()?.Lan is not { } lan)
        {
            return;
        }
        command(lan).Execute(row);
    }

    private ILanHost? Host()
    {
        DependencyObject? node = this;
        while (node is not null and not ILanHost)
        {
            node = VisualTreeHelper.GetParent(node);
        }
        return node as ILanHost;
    }
}
