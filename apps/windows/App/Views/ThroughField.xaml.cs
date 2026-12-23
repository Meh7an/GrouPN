using GrouPN.ViewModels.Rules;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;

namespace GrouPN.Views;

public sealed partial class ThroughField : UserControl
{
    public static readonly DependencyProperty ThroughProperty = DependencyProperty.Register(
        nameof(Through),
        typeof(Through),
        typeof(ThroughField),
        new PropertyMetadata(null));

    public ThroughField()
    {
        InitializeComponent();
    }

    /// <summary>The field's choices; null where there is nothing to pick.</summary>
    public Through? Through
    {
        get => (Through?)GetValue(ThroughProperty);
        set => SetValue(ThroughProperty, value);
    }
}
