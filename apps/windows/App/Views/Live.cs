using Microsoft.UI.Dispatching;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Automation.Peers;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;

namespace GrouPN.Views;

/// <summary>
/// Live regions that are announced. WinUI raises no LiveRegionChanged when a live TextBlock's
/// text or visibility changes, so <c>AutomationProperties.LiveSetting</c> alone is never read.
/// <c>Live.Setting</c> sets it and raises the event: on a TextBlock when it shows or its text
/// changes, on an InfoBar when its message changes while it stays open (an InfoBar announces
/// its own opening).
/// </summary>
public static class Live
{
    public static readonly DependencyProperty SettingProperty =
        DependencyProperty.RegisterAttached(
            "Setting",
            typeof(AutomationLiveSetting),
            typeof(Live),
            new PropertyMetadata(AutomationLiveSetting.Off, OnSettingChanged));

    // Set while a raise waits on the dispatcher, so a text and a visibility change bound in
    // the same update are announced once.
    private static readonly DependencyProperty PendingProperty =
        DependencyProperty.RegisterAttached(
            "Pending",
            typeof(bool),
            typeof(Live),
            new PropertyMetadata(false));

    public static AutomationLiveSetting GetSetting(DependencyObject element) =>
        (AutomationLiveSetting)element.GetValue(SettingProperty);

    public static void SetSetting(DependencyObject element, AutomationLiveSetting value) =>
        element.SetValue(SettingProperty, value);

    /// <summary>
    /// Has a screen reader say <paramref name="text"/> from <paramref name="source"/>; the
    /// newest text of one <paramref name="activity"/> replaces a queued older one.
    /// </summary>
    public static void Announce(UIElement source, string text, string activity, bool important)
    {
        if (string.IsNullOrEmpty(text))
        {
            return;
        }
        var peer = FrameworkElementAutomationPeer.FromElement(source)
            ?? FrameworkElementAutomationPeer.CreatePeerForElement(source);
        peer?.RaiseNotificationEvent(
            AutomationNotificationKind.Other,
            important
                ? AutomationNotificationProcessing.ImportantMostRecent
                : AutomationNotificationProcessing.MostRecent,
            text,
            activity);
    }

    /// <summary>
    /// Whether <paramref name="element"/> is on screen: in a window that shows, and neither it
    /// nor a parent collapsed. Views the switcher hides stay in the tree, and so does the
    /// hidden tray popup; their changes must stay quiet.
    /// </summary>
    public static bool IsShown(UIElement element)
    {
        if (element.XamlRoot is not { IsHostVisible: true })
        {
            return false;
        }
        DependencyObject? node = element;
        while (node is not null)
        {
            if (node is UIElement { Visibility: Visibility.Collapsed })
            {
                return false;
            }
            node = VisualTreeHelper.GetParent(node);
        }
        return true;
    }

    private static void OnSettingChanged(
        DependencyObject sender,
        DependencyPropertyChangedEventArgs args)
    {
        AutomationProperties.SetLiveSetting(sender, (AutomationLiveSetting)args.NewValue);
        if ((AutomationLiveSetting)args.OldValue != AutomationLiveSetting.Off)
        {
            return;
        }
        switch (sender)
        {
            case TextBlock text:
                text.RegisterPropertyChangedCallback(TextBlock.TextProperty, OnTextChanged);
                text.RegisterPropertyChangedCallback(UIElement.VisibilityProperty, OnTextChanged);
                break;
            case InfoBar bar:
                bar.RegisterPropertyChangedCallback(InfoBar.MessageProperty, OnMessageChanged);
                break;
        }
    }

    private static void OnTextChanged(DependencyObject sender, DependencyProperty property)
    {
        var text = (TextBlock)sender;
        if ((bool)text.GetValue(PendingProperty))
        {
            return;
        }
        text.SetValue(PendingProperty, true);
        DispatcherQueue.GetForCurrentThread()?.TryEnqueue(DispatcherQueuePriority.Low, () =>
        {
            text.SetValue(PendingProperty, false);
            if (IsShown(text) && !string.IsNullOrEmpty(text.Text))
            {
                (FrameworkElementAutomationPeer.FromElement(text)
                    ?? FrameworkElementAutomationPeer.CreatePeerForElement(text))
                    ?.RaiseAutomationEvent(AutomationEvents.LiveRegionChanged);
            }
        });
    }

    private static void OnMessageChanged(DependencyObject sender, DependencyProperty property)
    {
        var bar = (InfoBar)sender;
        // A bar that opens in the same update announces itself with the new message.
        if (bar.IsOpen && IsShown(bar))
        {
            Announce(
                bar,
                bar.Message,
                "GrouPNMessage",
                GetSetting(bar) == AutomationLiveSetting.Assertive);
        }
    }
}
