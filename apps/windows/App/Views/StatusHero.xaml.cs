using System.ComponentModel;
using GrouPN.ViewModels.Status;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation.Peers;
using Microsoft.UI.Xaml.Controls;
using Windows.UI.ViewManagement;

namespace GrouPN.Views;

/// <summary>
/// The status hero, at window size or, with <see cref="IsCompact"/>, at the tray popup's size.
/// </summary>
public sealed partial class StatusHero : UserControl
{
    public static readonly DependencyProperty ViewModelProperty = DependencyProperty.Register(
        nameof(ViewModel),
        typeof(StatusViewModel),
        typeof(StatusHero),
        new PropertyMetadata(null, OnViewModelChanged));

    // Segoe Fluent Icons: Power and Cancel.
    private const string PowerGlyph = "";
    private const string CancelGlyph = "";

    private readonly UISettings _settings = new();
    private bool _isCompact;

    public StatusHero()
    {
        InitializeComponent();
        Loaded += (_, _) => ApplyState(useTransitions: false);
        // Both settings change while the app runs; their events arrive off the UI thread.
        var dispatcher = DispatcherQueue;
        _settings.TextScaleFactorChanged += (_, _) => dispatcher.TryEnqueue(ApplySize);
        if (OperatingSystem.IsWindowsVersionAtLeast(10, 0, 19041))
        {
            _settings.AnimationsEnabledChanged +=
                (_, _) => dispatcher.TryEnqueue(() => ApplyState(useTransitions: false));
        }
    }

    public StatusViewModel? ViewModel
    {
        get => (StatusViewModel?)GetValue(ViewModelProperty);
        set => SetValue(ViewModelProperty, value);
    }

    /// <summary>The popup's smaller hero (96 px, label 12 px).</summary>
    public bool IsCompact
    {
        get => _isCompact;
        set
        {
            _isCompact = value;
            VisualStateManager.GoToState(this, value ? "Popup" : "Window", false);
            ApplySize();
        }
    }

    public static string Glyph(HeroAction action) =>
        action == HeroAction.Cancel ? CancelGlyph : PowerGlyph;

    private static void OnViewModelChanged(
        DependencyObject sender,
        DependencyPropertyChangedEventArgs args)
    {
        var hero = (StatusHero)sender;
        if (args.OldValue is StatusViewModel old)
        {
            old.PropertyChanged -= hero.OnStatusChanged;
        }
        if (args.NewValue is StatusViewModel model)
        {
            model.PropertyChanged += hero.OnStatusChanged;
        }
        hero.ApplyState(useTransitions: false);
    }

    private void OnStatusChanged(object? sender, PropertyChangedEventArgs args)
    {
        if (args.PropertyName == nameof(StatusViewModel.HeroState))
        {
            ApplyState(useTransitions: true);
        }
        else if (args.PropertyName == nameof(StatusViewModel.Title)
            && _isCompact
            && Live.IsShown(TitleText))
        {
            // The popup's title is its live region; the main window announces state changes
            // from its page, whichever view shows.
            FrameworkElementAutomationPeer.FromElement(TitleText)
                ?.RaiseAutomationEvent(AutomationEvents.LiveRegionChanged);
        }
    }

    private void ApplyState(bool useTransitions)
    {
        var state = ViewModel?.HeroState ?? HeroState.Off;
        var look = state switch
        {
            HeroState.Connected => "Connected",
            HeroState.Connecting or HeroState.Reconnecting => "Connecting",
            HeroState.Down => "Down",
            _ => "Off",
        };
        VisualStateManager.GoToState(this, look, useTransitions);
        var pulse = look == "Connecting" && _settings.AnimationsEnabled;
        VisualStateManager.GoToState(this, pulse ? "Pulsing" : "Still", useTransitions);
        VisualStateManager.GoToState(this, _isCompact ? "Popup" : "Window", false);
        ApplySize();
    }

    /// <summary>
    /// Sizes the round control and its ring to the design's 112 (popup 96) times Windows' Text
    /// size, so the glyph and label, which grow with it, stay inside the circle.
    /// </summary>
    private void ApplySize()
    {
        var key = _isCompact ? "GrouPNHeroPopupSize" : "GrouPNHeroSize";
        var size = (double)Application.Current.Resources[key]
            * Math.Max(1, _settings.TextScaleFactor);
        var round = new CornerRadius(size / 2);
        HeroButton.Width = size;
        HeroButton.Height = size;
        HeroButton.CornerRadius = round;
        Ring.Width = size;
        Ring.Height = size;
        Ring.CornerRadius = round;
    }
}
