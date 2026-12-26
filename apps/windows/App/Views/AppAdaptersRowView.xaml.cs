using GrouPN.ViewModels.Network;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;

namespace GrouPN.Views;

public sealed partial class AppAdaptersRowView : UserControl
{
    public static readonly DependencyProperty RowProperty = DependencyProperty.Register(
        nameof(Row),
        typeof(AppAdaptersRow),
        typeof(AppAdaptersRowView),
        new PropertyMetadata(null));

    public AppAdaptersRowView()
    {
        InitializeComponent();
    }

    public AppAdaptersRow? Row
    {
        get => (AppAdaptersRow?)GetValue(RowProperty);
        set => SetValue(RowProperty, value);
    }

    /// <summary>
    /// Puts focus on the row's menu button, as after a change, and scrolls to the whole row, of
    /// which focus alone shows only the button.
    /// </summary>
    public void FocusMenu()
    {
        MenuButton.Focus(FocusState.Programmatic);
        StartBringIntoView();
    }

    private async void OnChange(object sender, RoutedEventArgs args)
    {
        if (Row is { } row && Section() is { } section)
        {
            await section.ChangeAsync(row);
        }
    }

    private async void OnRemove(object sender, RoutedEventArgs args)
    {
        if (Row is { } row && Section() is { } section)
        {
            await section.RemoveAsync(row);
        }
    }

    private AppAdaptersSection? Section() => Ancestors.Find<AppAdaptersSection>(this);
}
