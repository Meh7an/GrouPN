using System.ComponentModel;
using GrouPN.ViewModels.Hubs;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Windows.System;
using Windows.UI.ViewManagement;

namespace GrouPN.Views;

/// <summary>
/// A hub's row. The arrow keys only move focus between the radio buttons and Space selects:
/// selecting a hub that is off would drop the VPN in Full.
/// </summary>
public sealed partial class HubRowView : UserControl
{
    public static readonly DependencyProperty RowProperty = DependencyProperty.Register(
        nameof(Row),
        typeof(HubRow),
        typeof(HubRowView),
        new PropertyMetadata(null, OnRowSet));

    private readonly UISettings _settings = new();

    public HubRowView()
    {
        InitializeComponent();
        Root.ContextFlyout = MoreButton.Flyout;
        Loaded += (_, _) => PlaceActions();
        var dispatcher = DispatcherQueue;
        _settings.TextScaleFactorChanged += (_, _) => dispatcher.TryEnqueue(PlaceActions);
    }

    public HubRow? Row
    {
        get => (HubRow?)GetValue(RowProperty);
        set => SetValue(RowProperty, value);
    }

    /// <summary>Puts focus on the row's radio button.</summary>
    public void FocusRow() => Radio.Focus(FocusState.Keyboard);

    /// <summary>Puts focus on the row's More button.</summary>
    public void FocusMore() => MoreButton.Focus(FocusState.Programmatic);

    private static void OnRowSet(DependencyObject owner, DependencyPropertyChangedEventArgs args)
    {
        var view = (HubRowView)owner;
        if (args.OldValue is HubRow old)
        {
            old.PropertyChanged -= view.OnRowChanged;
        }
        if (args.NewValue is HubRow row)
        {
            row.PropertyChanged += view.OnRowChanged;
        }
    }

    /// <summary>
    /// A button about to leave with the row's state hands its focus to the radio button. The
    /// row names its action before the button's visibility follows it.
    /// </summary>
    private void OnRowChanged(object? sender, PropertyChangedEventArgs args)
    {
        if (args.PropertyName == nameof(HubRow.Action)
            && Row is { HasAction: false }
            && ActionButton.FocusState != FocusState.Unfocused)
        {
            Radio.Focus(ActionButton.FocusState);
        }
    }

    /// <summary>
    /// The buttons sit beside the hub's text, or under it once large text would squeeze the
    /// text out.
    /// </summary>
    private void PlaceActions()
    {
        var stacked = TextScale.IsLarge(_settings);
        Grid.SetRow(Actions, stacked ? 2 : 0);
        Grid.SetColumn(Actions, stacked ? 0 : 1);
        Grid.SetColumnSpan(Actions, stacked ? 2 : 1);
        Grid.SetColumnSpan(Radio, stacked ? 2 : 1);
        Actions.Margin = new Thickness(stacked ? 32 : 0, 0, 0, 0);
    }

    private void OnRadioKey(object sender, KeyRoutedEventArgs args)
    {
        var step = args.Key switch
        {
            VirtualKey.Up or VirtualKey.Left => -1,
            VirtualKey.Down or VirtualKey.Right => 1,
            _ => 0,
        };
        if (step != 0 && Row is { } row && Page() is { } page)
        {
            page.FocusNextTo(row, step);
            args.Handled = true;
        }
    }

    private async void OnSelect(object sender, RoutedEventArgs args)
    {
        if (Row is { } row && Page()?.Hubs is { } hubs)
        {
            await hubs.SelectAsync(row.Id);
        }
    }

    private void OnAction(object sender, RoutedEventArgs args)
    {
        if (Row is { } row && Page()?.Hubs is { } hubs)
        {
            hubs.ActCommand.Execute(row);
        }
    }

    private void OnCopy(object sender, RoutedEventArgs args)
    {
        if (Row is { } row && Page()?.Hubs is { } hubs)
        {
            hubs.CopyAddressCommand.Execute(row);
        }
    }

    private async void OnRename(object sender, RoutedEventArgs args)
    {
        if (Row is { } row && Page() is { } page)
        {
            await page.RenameAsync(row);
        }
    }

    private async void OnRemove(object sender, RoutedEventArgs args)
    {
        if (Row is { } row && Page() is { } page)
        {
            await page.RemoveAsync(row);
        }
    }

    private HubsView? Page() => Ancestors.Find<HubsView>(this);
}
