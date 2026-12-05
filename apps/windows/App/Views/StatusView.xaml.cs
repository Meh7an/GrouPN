using CommunityToolkit.WinUI.Controls;
using GrouPN.ViewModels.Status;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;

namespace GrouPN.Views;

public sealed partial class StatusView : UserControl
{
    public static readonly DependencyProperty ViewModelProperty = DependencyProperty.Register(
        nameof(ViewModel),
        typeof(StatusViewModel),
        typeof(StatusView),
        new PropertyMetadata(null));

    public StatusView()
    {
        InitializeComponent();
    }

    public StatusViewModel? ViewModel
    {
        get => (StatusViewModel?)GetValue(ViewModelProperty);
        set => SetValue(ViewModelProperty, value);
    }

    private void OnProfilePicked(object sender, SelectionChangedEventArgs args)
    {
        if (sender is Segmented picker)
        {
            ViewModel?.PickProfileAt(picker.SelectedIndex);
        }
    }

    private async void OnChangeExitClick(object sender, RoutedEventArgs args)
    {
        if (ViewModel is not { } model)
        {
            return;
        }
        var picker = model.CreateExitPicker();
        var dialog = new ExitPickerDialog(picker) { XamlRoot = XamlRoot };
        if (await dialog.ShowAsync() == ContentDialogResult.Primary)
        {
            await model.SelectExitCommand.ExecuteAsync(picker.Chosen);
        }
    }

    private async void OnChangeAddressClick(object sender, RoutedEventArgs args)
    {
        if (ViewModel?.CreateAddressChange() is not { } change)
        {
            return;
        }
        var dialog = new AddressChangeDialog(change) { XamlRoot = XamlRoot };
        await dialog.ShowAsync();
    }
}
