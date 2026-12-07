using CommunityToolkit.WinUI.Controls;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;

namespace GrouPN.Views;

/// <summary>
/// Gives focus back to a profile picker once it is on again. Picking a profile turns the picker
/// off while the tunnel switches, and XAML then moves focus on to the next control; without
/// this, a keyboard or screen reader user lands on Copy address after every switch.
/// </summary>
public static class FocusReturn
{
    public static readonly DependencyProperty IsEnabledProperty =
        DependencyProperty.RegisterAttached(
            "IsEnabled",
            typeof(bool),
            typeof(FocusReturn),
            new PropertyMetadata(false, OnIsEnabledChanged));

    // Where XAML put focus when the picker went off; focus returns only if it is still there.
    private static readonly DependencyProperty MovedToProperty =
        DependencyProperty.RegisterAttached(
            "MovedTo",
            typeof(DependencyObject),
            typeof(FocusReturn),
            new PropertyMetadata(null));

    public static bool GetIsEnabled(DependencyObject element) =>
        (bool)element.GetValue(IsEnabledProperty);

    public static void SetIsEnabled(DependencyObject element, bool value) =>
        element.SetValue(IsEnabledProperty, value);

    private static void OnIsEnabledChanged(
        DependencyObject sender,
        DependencyPropertyChangedEventArgs args)
    {
        if (sender is not Segmented picker || !(bool)args.NewValue || (bool)args.OldValue)
        {
            return;
        }
        picker.LosingFocus += OnLosingFocus;
        picker.IsEnabledChanged += OnPickerEnabledChanged;
    }

    private static bool IsWithin(object? focused, DependencyObject picker)
    {
        var node = focused as DependencyObject;
        while (node is not null && !ReferenceEquals(node, picker))
        {
            node = VisualTreeHelper.GetParent(node);
        }
        return node is not null;
    }

    private static void OnLosingFocus(UIElement sender, LosingFocusEventArgs args)
    {
        var picker = (Segmented)sender;
        if (!picker.IsEnabled)
        {
            picker.SetValue(MovedToProperty, args.NewFocusedElement);
        }
    }

    private static void OnPickerEnabledChanged(
        object sender,
        DependencyPropertyChangedEventArgs args)
    {
        var picker = (Segmented)sender;
        if (!(bool)args.NewValue)
        {
            // Focus may still be inside as the picker goes off, and moves on afterwards.
            if (picker.XamlRoot is { } root
                && picker.GetValue(MovedToProperty) is null
                && IsWithin(FocusManager.GetFocusedElement(root), picker))
            {
                picker.DispatcherQueue.TryEnqueue(() =>
                    picker.SetValue(MovedToProperty, FocusManager.GetFocusedElement(root)));
            }
            return;
        }
        if (picker.GetValue(MovedToProperty) is not DependencyObject moved)
        {
            return;
        }
        // The items are on again only once this change has gone through. A switch can turn
        // the picker on and straight off again, so the record stays until focus is back or
        // the user has moved it.
        picker.DispatcherQueue.TryEnqueue(() =>
        {
            if (!ReferenceEquals(FocusManager.GetFocusedElement(picker.XamlRoot), moved))
            {
                picker.ClearValue(MovedToProperty);
            }
            else if (picker.IsEnabled
                && picker.ContainerFromIndex(picker.SelectedIndex) is Control item
                && item.Focus(FocusState.Programmatic))
            {
                picker.ClearValue(MovedToProperty);
            }
        });
    }
}
