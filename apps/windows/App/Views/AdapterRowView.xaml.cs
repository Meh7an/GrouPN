using GrouPN.Agent.V1;
using GrouPN.ViewModels.Network;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;

namespace GrouPN.Views;

public sealed partial class AdapterRowView : UserControl
{
    public static readonly DependencyProperty RowProperty = DependencyProperty.Register(
        nameof(Row),
        typeof(AdapterRow),
        typeof(AdapterRowView),
        new PropertyMetadata(null));

    public AdapterRowView()
    {
        InitializeComponent();
    }

    public AdapterRow? Row
    {
        get => (AdapterRow?)GetValue(RowProperty);
        set => SetValue(RowProperty, value);
    }

    /// <summary>The Segoe Fluent Icons glyph for an adapter's kind.</summary>
    public static string Glyph(AdapterKind? kind) =>
        kind switch
        {
            AdapterKind.Wired => "",
            AdapterKind.Wireless => "",
            AdapterKind.Tunnel => "",
            AdapterKind.Virtual => "",
            _ => "",
        };

    public static bool Is(int index, int choice) => index == choice;

    /// <summary>Puts focus on the row's menu button, as after a move.</summary>
    public void FocusMenu() => MenuButton.Focus(FocusState.Programmatic);

    private async void OnRule(object sender, RoutedEventArgs args)
    {
        if (Row is { } row
            && sender is FrameworkElement { Tag: string tag }
            && int.TryParse(tag, out var index)
            && Ancestors.Find<AdaptersView>(this) is { } view)
        {
            await view.ChangeAsync(row.Id, page => page.SetRuleAsync(row, index));
        }
    }

    private async void OnMoveUp(object sender, RoutedEventArgs args) => await MoveAsync(up: true);

    private async void OnMoveDown(object sender, RoutedEventArgs args) =>
        await MoveAsync(up: false);

    private async void OnMoveUpKey(
        KeyboardAccelerator sender,
        KeyboardAcceleratorInvokedEventArgs args)
    {
        args.Handled = Row?.CanMoveUp == true;
        await MoveAsync(up: true);
    }

    private async void OnMoveDownKey(
        KeyboardAccelerator sender,
        KeyboardAcceleratorInvokedEventArgs args)
    {
        args.Handled = Row?.CanMoveDown == true;
        await MoveAsync(up: false);
    }

    private Task MoveAsync(bool up)
    {
        if (Row is not { } row
            || !(up ? row.CanMoveUp : row.CanMoveDown)
            || Ancestors.Find<AdaptersView>(this) is not { } view)
        {
            return Task.CompletedTask;
        }
        return view.ChangeAsync(row.Id, page => page.MoveAsync(row, up ? -1 : 1));
    }
}
