using System.Globalization;
using System.Windows.Input;
using CommunityToolkit.WinUI.Controls;
using GrouPN.ViewModels;
using GrouPN.ViewModels.Lan;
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

    public static readonly DependencyProperty ShowAdaptersProperty = DependencyProperty.Register(
        nameof(ShowAdapters),
        typeof(ICommand),
        typeof(StatusView),
        new PropertyMetadata(null));

    public static readonly DependencyProperty ShowServicesProperty = DependencyProperty.Register(
        nameof(ShowServices),
        typeof(ICommand),
        typeof(StatusView),
        new PropertyMetadata(null));

    public static readonly DependencyProperty ShowHubsProperty = DependencyProperty.Register(
        nameof(ShowHubs),
        typeof(ICommand),
        typeof(StatusView),
        new PropertyMetadata(null));

    public static readonly DependencyProperty LanProperty = DependencyProperty.Register(
        nameof(Lan),
        typeof(LanViewModel),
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

    /// <summary>The peers' names, for the one others reach this device by.</summary>
    public LanViewModel? Lan
    {
        get => (LanViewModel?)GetValue(LanProperty);
        set => SetValue(LanProperty, value);
    }

    /// <summary>"Copy my name (laptop-07)".</summary>
    public static string CopyNameLabel(string? name) =>
        string.Format(CultureInfo.CurrentCulture, Strings.CopyMyName, name);

    /// <summary>Copying a peer's address has its notice on the page it is on.</summary>
    public static bool IsNameCopied(string? notice) => notice == Strings.NameCopied;

    /// <summary>The Network row's Adapters, which opens the Network adapters page.</summary>
    public ICommand? ShowAdapters
    {
        get => (ICommand?)GetValue(ShowAdaptersProperty);
        set => SetValue(ShowAdaptersProperty, value);
    }

    /// <summary>The kept services row's Services, which opens the Services view.</summary>
    public ICommand? ShowServices
    {
        get => (ICommand?)GetValue(ShowServicesProperty);
        set => SetValue(ShowServicesProperty, value);
    }

    /// <summary>The rules row's Edit rules, which opens the Rules view.</summary>
    public ICommand? ShowRules
    {
        get => (ICommand?)GetValue(ShowRulesProperty);
        set => SetValue(ShowRulesProperty, value);
    }

    /// <summary>The Hubs row's Manage hubs, which opens the Hubs page.</summary>
    public ICommand? ShowHubs
    {
        get => (ICommand?)GetValue(ShowHubsProperty);
        set => SetValue(ShowHubsProperty, value);
    }

    /// <summary>The address starts its row where its label sits over it, else after it.</summary>
    public static int AddressColumn(bool labelOver) => labelOver ? 0 : 1;

    public static int AddressSpan(bool labelOver) => labelOver ? 2 : 1;

    /// <summary>
    /// Manage hubs, Change exit route and Adapters sit beside their rows' text, or under it once
    /// large text would squeeze the text out.
    /// </summary>
    private void PlaceExitLink()
    {
        var stacked = TextScale.IsLarge(_settings);
        foreach (var link in new[] { HubsLink, ExitLink, NetworkLink })
        {
            Grid.SetRow(link, stacked ? 1 : 0);
            Grid.SetColumn(link, stacked ? 0 : 2);
            Grid.SetColumnSpan(link, stacked ? 3 : 1);
        }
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

    private void OnCopyNameClick(object sender, RoutedEventArgs args)
    {
        if (Lan is { OwnName: { } name } lan)
        {
            lan.CopyNameCommand.Execute(name);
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
