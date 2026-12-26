using System.ComponentModel;
using GrouPN.ViewModels.Rules;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Windows.System;

namespace GrouPN.Views;

public sealed partial class AppChooserView : UserControl
{
    public static readonly DependencyProperty PickerProperty = DependencyProperty.Register(
        nameof(Picker),
        typeof(AppPicker),
        typeof(AppChooserView),
        new PropertyMetadata(null, OnPickerSet));

    private bool _isOpen;

    public AppChooserView()
    {
        InitializeComponent();
    }

    public AppPicker? Picker
    {
        get => (AppPicker?)GetValue(PickerProperty);
        set => SetValue(PickerProperty, value);
    }

    /// <summary>
    /// Focuses the search and reads the apps, as the dialog opens. The dialog's binding may set
    /// the picker only after that: the apps are read then.
    /// </summary>
    public async Task StartAsync()
    {
        _isOpen = true;
        FocusSearch();
        await LoadAsync();
    }

    private async Task LoadAsync()
    {
        if (_isOpen && Picker is { } picker)
        {
            await picker.LoadCommand.ExecuteAsync(null);
        }
    }

    public void FocusSearch() => Search.Focus(FocusState.Programmatic);

    /// <summary>The search box keeps Esc for itself, which closes the dialog everywhere else.</summary>
    private void OnSearchKey(object sender, KeyRoutedEventArgs args)
    {
        if (args.Key == VirtualKey.Escape && Ancestors.Find<ContentDialog>(this) is { } dialog)
        {
            args.Handled = true;
            dialog.Hide();
        }
    }

    private static void OnPickerSet(
        DependencyObject owner,
        DependencyPropertyChangedEventArgs args)
    {
        var view = (AppChooserView)owner;
        if (args.OldValue is AppPicker old)
        {
            old.Announced -= view.OnAnnounced;
            old.PropertyChanged -= view.OnPickerChanged;
        }
        if (args.NewValue is AppPicker picker)
        {
            picker.Announced += view.OnAnnounced;
            picker.PropertyChanged += view.OnPickerChanged;
            _ = view.LoadAsync();
        }
    }

    private void OnAnnounced(object? sender, string text) =>
        Live.Announce(Search, text, "GrouPNApps", important: false);

    private void OnPickerChanged(object? sender, PropertyChangedEventArgs args)
    {
        if (args.PropertyName == nameof(AppPicker.Chosen) && Picker?.Chosen is { } chosen)
        {
            AppList.ScrollIntoView(chosen);
        }
    }

    /// <summary>An app that can't be chosen here is off; its line says why.</summary>
    private void OnContainerChanging(
        ListViewBase sender,
        ContainerContentChangingEventArgs args) =>
        args.ItemContainer.IsEnabled = args.Item is not AppChoice { CanChoose: false };

    private void OnChosen(object sender, SelectionChangedEventArgs args)
    {
        // A new list from a search clears the selection; the picker drops a choice it no
        // longer shows on its own.
        if (sender is ListView { SelectedItem: AppChoice choice } && Picker is { } picker)
        {
            picker.Chosen = choice;
        }
    }
}
