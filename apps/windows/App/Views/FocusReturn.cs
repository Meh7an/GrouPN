using CommunityToolkit.WinUI.Controls;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;

namespace GrouPN.Views;

/// <summary>
/// Gives focus back to a control once it is on again. Picking a profile turns the picker off
/// while the tunnel switches, and XAML then moves focus on to the next control; without this, a
/// keyboard or screen reader user lands on Copy address after every switch. A switch that is
/// off while its change is saved loses focus the same way.
/// </summary>
public static class FocusReturn
{
    public static readonly DependencyProperty IsEnabledProperty =
        DependencyProperty.RegisterAttached(
            "IsEnabled",
            typeof(bool),
            typeof(FocusReturn),
            new PropertyMetadata(false, OnIsEnabledChanged));

    // Where XAML put focus when the control went off; focus returns only if it is still there.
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
        if (sender is not Control control || !(bool)args.NewValue || (bool)args.OldValue)
        {
            return;
        }
        control.LosingFocus += OnLosingFocus;
        control.IsEnabledChanged += OnControlEnabledChanged;
    }

    /// <summary>What takes focus: a picker's selected item, or the control itself.</summary>
    private static Control? TargetOf(Control control) => control is Segmented picker
        ? picker.ContainerFromIndex(picker.SelectedIndex) as Control
        : control;

    private static bool IsWithin(object? focused, DependencyObject control)
    {
        var node = focused as DependencyObject;
        while (node is not null && !ReferenceEquals(node, control))
        {
            node = VisualTreeHelper.GetParent(node);
        }
        return node is not null;
    }

    private static void OnLosingFocus(UIElement sender, LosingFocusEventArgs args)
    {
        var control = (Control)sender;
        if (!control.IsEnabled)
        {
            control.SetValue(MovedToProperty, args.NewFocusedElement);
        }
    }

    private static void OnControlEnabledChanged(
        object sender,
        DependencyPropertyChangedEventArgs args)
    {
        var control = (Control)sender;
        if (!(bool)args.NewValue)
        {
            // Focus may still be inside as the control goes off, and moves on afterwards.
            if (control.XamlRoot is { } root
                && control.GetValue(MovedToProperty) is null
                && IsWithin(FocusManager.GetFocusedElement(root), control))
            {
                control.DispatcherQueue.TryEnqueue(() =>
                    control.SetValue(MovedToProperty, FocusManager.GetFocusedElement(root)));
            }
            return;
        }
        if (control.GetValue(MovedToProperty) is not DependencyObject moved)
        {
            return;
        }
        // A picker's items are on again only once this change has gone through. A tunnel switch
        // can turn the picker on and straight off again, so the record stays until focus is
        // back or the user has moved it.
        control.DispatcherQueue.TryEnqueue(() =>
        {
            if (!ReferenceEquals(FocusManager.GetFocusedElement(control.XamlRoot), moved))
            {
                control.ClearValue(MovedToProperty);
            }
            else if (control.IsEnabled
                && TargetOf(control) is { } target
                && target.Focus(FocusState.Programmatic))
            {
                control.ClearValue(MovedToProperty);
            }
        });
    }
}
