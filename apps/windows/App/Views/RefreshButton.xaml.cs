using GrouPN.ViewModels;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;

namespace GrouPN.Views;

public sealed partial class RefreshButton : UserControl
{
    public static readonly DependencyProperty ShellProperty = DependencyProperty.Register(
        nameof(Shell),
        typeof(ShellViewModel),
        typeof(RefreshButton),
        new PropertyMetadata(null));

    public RefreshButton()
    {
        InitializeComponent();
    }

    public ShellViewModel? Shell
    {
        get => (ShellViewModel?)GetValue(ShellProperty);
        set => SetValue(ShellProperty, value);
    }
}
