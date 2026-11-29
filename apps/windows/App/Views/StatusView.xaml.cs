using GrouPN.ViewModels.Status;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;

namespace GrouPN.Views;

public sealed partial class StatusView : UserControl
{
    public static readonly DependencyProperty ViewModelProperty = DependencyProperty.Register(
        nameof(ViewModel),
        typeof(StatusViewModel),
        typeof(StatusView),
        new PropertyMetadata(null));

    public StatusView()
    {
        InitializeComponent();
    }

    public StatusViewModel? ViewModel
    {
        get => (StatusViewModel?)GetValue(ViewModelProperty);
        set => SetValue(ViewModelProperty, value);
    }
}
