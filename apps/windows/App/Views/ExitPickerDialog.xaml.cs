using GrouPN.Agent.V1;
using GrouPN.ViewModels.Status;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;

namespace GrouPN.Views;

public sealed partial class ExitPickerDialog : ContentDialog
{
    public ExitPickerDialog(ExitPicker picker)
    {
        Picker = picker;
        InitializeComponent();
        RealityChoice.IsChecked = picker.Chosen == Exit.Reality;
        CdnChoice.IsChecked = picker.Chosen == Exit.Cdn;
    }

    public ExitPicker Picker { get; }

    private void OnRealityChecked(object sender, RoutedEventArgs args) =>
        Picker.Chosen = Exit.Reality;

    private void OnCdnChecked(object sender, RoutedEventArgs args) => Picker.Chosen = Exit.Cdn;
}
