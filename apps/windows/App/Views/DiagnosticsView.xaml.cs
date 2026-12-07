using GrouPN.ViewModels.Diagnostics;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;

namespace GrouPN.Views;

public sealed partial class DiagnosticsView : UserControl
{
    public static readonly DependencyProperty DiagnosticsProperty = DependencyProperty.Register(
        nameof(Diagnostics),
        typeof(DiagnosticsViewModel),
        typeof(DiagnosticsView),
        new PropertyMetadata(null));

    public DiagnosticsView()
    {
        InitializeComponent();
    }

    public DiagnosticsViewModel? Diagnostics
    {
        get => (DiagnosticsViewModel?)GetValue(DiagnosticsProperty);
        set => SetValue(DiagnosticsProperty, value);
    }
}
