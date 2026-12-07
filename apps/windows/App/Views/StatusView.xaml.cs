using System.Windows.Input;
using CommunityToolkit.WinUI.Controls;
using GrouPN.ViewModels.Status;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Windows.UI.ViewManagement;

namespace GrouPN.Views;

public sealed partial class StatusView : UserControl
{
    public static readonly DependencyProperty ViewModelProperty = DependencyProperty.Register(
        nameof(ViewModel),
        typeof(StatusViewModel),
        typeof(StatusView),
        new PropertyMetadata(null));

    public static readonly DependencyProperty ShowRulesProperty = DependencyProperty.Register(
        nameof(ShowRules),
        typeof(ICommand),
        typeof(StatusView),
        new PropertyMetadata(null));

    public static readonly DependencyProperty ShowDiagnosticsProperty =
        DependencyProperty.Register(
            nameof(ShowDiagnostics),
            typeof(ICommand),
            typeof(StatusView),
            new PropertyMetadata(null));

    private readonly UISettings _settings = new();

    public StatusView()
    {
        InitializeComponent();
        Loaded += (_, _) => PlaceExitLink();
        var dispatcher = DispatcherQueue;
        _settings.TextScaleFactorChanged += (_, _) => dispatcher.TryEnqueue(PlaceExitLink);
    }

    /// <summary>The banners' Open diagnostics, which opens the Diagnostics page.</summary>
    public ICommand? ShowDiagnostics
    {
        get => (ICommand?)GetValue(ShowDiagnosticsProperty);
        set => SetValue(ShowDiagnosticsProperty, value);
    }

    public StatusViewModel? ViewModel
    {
        get => (StatusViewModel?)GetValue(ViewModelProperty);
        set => SetValue(ViewModelProperty, value);
    }

    /// <summary>The rules row's Edit rules, which opens the Rules view.</summary>
    public ICommand? ShowRules
    {
        get => (ICommand?)GetValue(ShowRulesProperty);
        set => SetValue(ShowRulesProperty, value);
    }

    /// <summary>
    /// Change exit route sits beside the exit's name, or under it once large text would squeeze
    /// the name out.
    /// </summary>
    private void PlaceExitLink()
    {
        var stacked = TextScale.IsLarge(_settings);
        Grid.SetRow(ExitLink, stacked ? 1 : 0);
        Grid.SetColumn(ExitLink, stacked ? 0 : 2);
        Grid.SetColumnSpan(ExitLink, stacked ? 3 : 1);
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
