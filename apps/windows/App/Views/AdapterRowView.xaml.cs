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
            && Page() is { } page)
        {
            Ancestors.Find<AdaptersView>(this)?.FollowFocus(row.Id);
            await page.SetRuleAsync(row, index);
        }
    }

    private void OnMoveUp(object sender, RoutedEventArgs args) => Move(up: true);

    private void OnMoveDown(object sender, RoutedEventArgs args) => Move(up: false);

    private void OnMoveUpKey(KeyboardAccelerator sender, KeyboardAcceleratorInvokedEventArgs args)
    {
        args.Handled = Row?.CanMoveUp == true;
        Move(up: true);
    }

    private void OnMoveDownKey(KeyboardAccelerator sender, KeyboardAcceleratorInvokedEventArgs args)
    {
        args.Handled = Row?.CanMoveDown == true;
        Move(up: false);
    }

    private void Move(bool up)
    {
        if (Row is not { } row || Page() is not { } page)
        {
            return;
        }
        if (up && row.CanMoveUp)
        {
            page.MoveUpCommand.Execute(row);
        }
        else if (!up && row.CanMoveDown)
        {
            page.MoveDownCommand.Execute(row);
        }
    }

    private AdaptersViewModel? Page() => Ancestors.Find<AdaptersView>(this)?.Adapters;
}
