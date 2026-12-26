using GrouPN.ViewModels.Rules;
using Microsoft.UI.Xaml.Controls;

namespace GrouPN.Views;

/// <summary>Reads the apps as it opens, and stays open after a refused add.</summary>
public sealed partial class AppPickerDialog : ContentDialog
{
    private readonly Func<AppPicker, Task<bool>> _save;

    public AppPickerDialog(AppPicker picker, Func<AppPicker, Task<bool>> save)
    {
        _save = save;
        Picker = picker;
        InitializeComponent();
    }

    public AppPicker Picker { get; }

    private async void OnOpened(ContentDialog sender, ContentDialogOpenedEventArgs args) =>
        await Chooser.StartAsync();

    private async void OnSaveClick(ContentDialog sender, ContentDialogButtonClickEventArgs args)
    {
        var deferral = args.GetDeferral();
        args.Cancel = !await _save(Picker);
        deferral.Complete();
    }

    private void OnClosing(ContentDialog sender, ContentDialogClosingEventArgs args)
    {
        if (Picker.IsSaving)
        {
            args.Cancel = true;
        }
    }
}
