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
        else if (args.PropertyName == nameof(StatusViewModel.Title))
        {
            // The state title is the live region the design asks for.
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
    }
}
