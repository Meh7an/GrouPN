using System.ComponentModel;
using GrouPN.ViewModels.Rules;
using Microsoft.UI.Xaml;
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
        picker.Announced += OnAnnounced;
        picker.PropertyChanged += OnPickerChanged;
    }

    public AppPicker Picker { get; }

    private void OnAnnounced(object? sender, string text) =>
        Live.Announce(Search, text, "GrouPNApps", important: false);

    private void OnPickerChanged(object? sender, PropertyChangedEventArgs args)
    {
        if (args.PropertyName == nameof(AppPicker.Chosen) && Picker.Chosen is { } chosen)
        {
            AppList.ScrollIntoView(chosen);
        }
    }

    private async void OnOpened(ContentDialog sender, ContentDialogOpenedEventArgs args)
    {
        Search.Focus(FocusState.Programmatic);
        await Picker.LoadCommand.ExecuteAsync(null);
    }

    private void OnChosen(object sender, SelectionChangedEventArgs args)
    {
        // A new list from a search clears the selection; the picker drops a choice it no
        // longer shows on its own.
        if (sender is ListView { SelectedItem: AppChoice choice })
        {
            Picker.Chosen = choice;
        }
    }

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
