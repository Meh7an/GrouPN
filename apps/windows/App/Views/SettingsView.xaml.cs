using GrouPN.ViewModels.Settings;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;

namespace GrouPN.Views;

public sealed partial class SettingsView : UserControl
{
    public static readonly DependencyProperty SettingsProperty = DependencyProperty.Register(
        nameof(Settings),
        typeof(SettingsViewModel),
        typeof(SettingsView),
        new PropertyMetadata(null, OnSettingsChanged));

    public static readonly DependencyProperty LocalNetworkProperty = DependencyProperty.Register(
        nameof(LocalNetwork),
        typeof(LocalNetworkViewModel),
        typeof(SettingsView),
        new PropertyMetadata(null));

    public SettingsView()
    {
        InitializeComponent();
    }

    public LocalNetworkViewModel? LocalNetwork
    {
        get => (LocalNetworkViewModel?)GetValue(LocalNetworkProperty);
        set => SetValue(LocalNetworkProperty, value);
    }

    public SettingsViewModel? Settings
    {
        get => (SettingsViewModel?)GetValue(SettingsProperty);
        set => SetValue(SettingsProperty, value);
    }

    /// <summary>
    /// Whether the Result row's icon numbered <paramref name="index"/> shows; x:Bind takes
    /// numbers as arguments, not enum values.
    /// </summary>
    public static Visibility Shows(UpdateTone tone, int index) =>
        (int)tone == index ? Visibility.Visible : Visibility.Collapsed;

    public static bool Spins(UpdateTone tone) => tone == UpdateTone.Progress;

    private static void OnSettingsChanged(
        DependencyObject sender,
        DependencyPropertyChangedEventArgs args)
    {
        var view = (SettingsView)sender;
        if (args.OldValue is SettingsViewModel old)
        {
            old.Announced -= view.OnAnnounced;
        }
        if (args.NewValue is SettingsViewModel settings)
        {
            settings.Announced += view.OnAnnounced;
        }
    }

    /// <summary>
    /// A new result is said once; the row's own text also changes as its relative time moves,
    /// so it is no live region.
    /// </summary>
    private void OnAnnounced(object? sender, string text)
    {
        if (Live.IsShown(ResultText))
        {
            Live.Announce(ResultText, text, "GrouPNUpdates", important: false);
        }
    }

    private async void OnLocalNetworkToggled(object sender, RoutedEventArgs args)
    {
        // As below: the binding's own move of the switch is no change.
        if (LocalNetwork is { } localNetwork && LocalNetworkSwitch.IsOn != localNetwork.IsOn)
        {
            await localNetwork.SetAsync(LocalNetworkSwitch.IsOn);
        }
    }

    private async void OnAutoUpdateToggled(object sender, RoutedEventArgs args)
    {
        // The binding sets the switch too; only a move away from the model's value is a change.
        if (Settings is { } settings && AutoUpdateSwitch.IsOn != settings.AutoUpdate)
        {
            await settings.SetAutoUpdateAsync(AutoUpdateSwitch.IsOn);
        }
    }
}
