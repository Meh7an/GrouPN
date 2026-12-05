using GrouPN.ViewModels;
using GrouPN.ViewModels.Local;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;

namespace GrouPN.Views;

public sealed partial class LocalServicesView : UserControl, ILocalServicesHost
{
    public static readonly DependencyProperty LocalProperty = DependencyProperty.Register(
        nameof(Local),
        typeof(LocalServicesViewModel),
        typeof(LocalServicesView),
        new PropertyMetadata(null));

    public LocalServicesView()
    {
        InitializeComponent();
    }

    public LocalServicesViewModel? Local
    {
        get => (LocalServicesViewModel?)GetValue(LocalProperty);
        set => SetValue(LocalProperty, value);
    }

    public static string FailedTitle(bool loadFailed) =>
        loadFailed ? Strings.LocalServicesFailedTitle : "";

    public async Task EditAsync(LocalServiceRow? row)
    {
        if (Local is not { } local || !local.CanEdit)
        {
            return;
        }
        var editor = local.CreateEditor(row);
        var dialog = new LocalServiceDialog(editor, edited => local.SaveEditorAsync(edited, row))
        {
            XamlRoot = XamlRoot,
        };
        await dialog.ShowAsync();
    }

    private async void OnAdd(object sender, RoutedEventArgs args) => await EditAsync(null);
}
