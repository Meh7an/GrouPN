using CommunityToolkit.Mvvm.Input;
using GrouPN.ViewModels;
using GrouPN.ViewModels.Lan;
using Microsoft.UI.Dispatching;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;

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

    /// <summary>The level menu's last choice, with the product's name.</summary>
    public static string FullChoice => ProductInfo.Fill(Strings.LevelFull);

    /// <summary>Puts focus on the row's More button.</summary>
    public void FocusMore() => MoreButton.Focus(FocusState.Programmatic);

    private async void OnLevel(object sender, RoutedEventArgs args)
    {
        if (sender is FrameworkElement { Tag: string tag } && int.TryParse(tag, out var index))
        {
            await ChangeAsync((lan, row) => lan.SetLevelAsync(row, index));
        }
    }

    private async void OnHubOnly(object sender, RoutedEventArgs args)
    {
        if (sender is ToggleMenuFlyoutItem { IsChecked: var hubOnly })
        {
            await ChangeAsync((lan, row) => lan.SetHubOnlyAsync(row, hubOnly));
        }
    }

    /// <summary>
    /// Makes a change from the level menu, then puts focus back on the same service's More
    /// button: reading the list again rebuilds the rows, which took focus away with this one.
    /// </summary>
    private async Task ChangeAsync(Func<LanViewModel, ServiceRow, Task> change)
    {
        if (Row is not { } row || Ancestors.Find<ILanHost>(this) is not { Lan: { } lan } host)
        {
            return;
        }
        await change(lan, row);
        // The menu marked the pick on its own; a refused one goes back to what the row says.
        Bindings.Update();
        if (host is DependencyObject page)
        {
            // Low priority runs after the layout pass that builds the new rows.
            DispatcherQueue.TryEnqueue(DispatcherQueuePriority.Low, () => Ancestors
                .Below<ServiceRowView>(page, view => view.Row?.LevelGroup == row.LevelGroup)
                ?.FocusMore());
        }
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
        if (Row is not { } row || Ancestors.Find<ILanHost>(this)?.Lan is not { } lan)
        {
            return;
        }
        command(lan).Execute(row);
    }
}
