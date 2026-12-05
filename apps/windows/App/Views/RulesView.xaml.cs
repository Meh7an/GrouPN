using GrouPN.ViewModels;
using GrouPN.ViewModels.Rules;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;

namespace GrouPN.Views;

public sealed partial class RulesView : UserControl, IRulesHost
{
    public static readonly DependencyProperty RulesProperty = DependencyProperty.Register(
        nameof(Rules),
        typeof(RulesViewModel),
        typeof(RulesView),
        new PropertyMetadata(null));

    public RulesView()
    {
        InitializeComponent();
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
