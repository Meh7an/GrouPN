using GrouPN.ViewModels;
using GrouPN.ViewModels.Rules;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Windows.UI.ViewManagement;

namespace GrouPN.Views;

public sealed partial class RulesView : UserControl, IRulesHost
{
    public static readonly DependencyProperty RulesProperty = DependencyProperty.Register(
        nameof(Rules),
        typeof(RulesViewModel),
        typeof(RulesView),
        new PropertyMetadata(null));

    private readonly UISettings _settings = new();

    public RulesView()
    {
        InitializeComponent();
        Loaded += (_, _) => PlaceFilter();
        var dispatcher = DispatcherQueue;
        _settings.TextScaleFactorChanged += (_, _) => dispatcher.TryEnqueue(PlaceFilter);
        RegisterPropertyChangedCallback(RulesProperty, (_, _) => WatchFilterShown());
    }

    /// <summary>
    /// The filter shows as segments, or as a drop-down once large text would cut their counts
    /// off; either only while the lists hold a rule.
    /// </summary>
    private void PlaceFilter()
    {
        var shown = Rules?.IsFilterShown == true;
        var large = TextScale.IsLarge(_settings);
        FilterBar.Visibility = shown && !large ? Visibility.Visible : Visibility.Collapsed;
        FilterBox.Visibility = shown && large ? Visibility.Visible : Visibility.Collapsed;
    }

    private void WatchFilterShown()
    {
        if (Rules is { } rules)
        {
            rules.PropertyChanged += (_, changed) =>
            {
                if (changed.PropertyName == nameof(RulesViewModel.IsFilterShown))
                {
                    PlaceFilter();
                }
            };
        }
        PlaceFilter();
    }

    public RulesViewModel? Rules
    {
        get => (RulesViewModel?)GetValue(RulesProperty);
        set => SetValue(RulesProperty, value);
    }

    public static string EmptyBody => ProductInfo.Fill(Strings.RulesEmptyBody);

    public static string FailedTitle(bool loadFailed) =>
        loadFailed ? Strings.RulesFailedTitle : "";

    public static InfoBarSeverity StateSeverity(bool bypassed) =>
        bypassed ? InfoBarSeverity.Warning : InfoBarSeverity.Informational;

    public async Task EditAsync(RuleRow? row)
    {
        if (Rules is not { } rules || !rules.CanEdit)
        {
            return;
        }
        var dialog = new RuleDialog(rules.CreateEditor(row), rules.SaveEditorAsync)
        {
            XamlRoot = XamlRoot,
        };
        await dialog.ShowAsync();
    }

    private async void OnAdd(object sender, RoutedEventArgs args) => await EditAsync(null);

    private async void OnAddApp(object sender, RoutedEventArgs args)
    {
        if (Rules is not { } rules || !rules.CanEdit)
        {
            return;
        }
        var dialog = new AppPickerDialog(rules.CreateAppPicker(), rules.SaveAppPickerAsync)
        {
            XamlRoot = XamlRoot,
        };
        await dialog.ShowAsync();
    }

    private async void OnImport(object sender, RoutedEventArgs args)
    {
        if (Rules is not { } rules || await rules.PreviewImportAsync() is not { } preview)
        {
            return;
        }
        var dialog = new RuleImportDialog(preview) { XamlRoot = XamlRoot };
        if (await dialog.ShowAsync() == ContentDialogResult.Primary)
        {
            await rules.ImportAsync(preview);
        }
    }
}
