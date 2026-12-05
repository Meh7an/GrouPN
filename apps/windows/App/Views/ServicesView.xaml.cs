using GrouPN.ViewModels;
using GrouPN.ViewModels.Lan;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;

namespace GrouPN.Views;

public sealed partial class ServicesView : UserControl, ILanHost
{
    public static readonly DependencyProperty ShellProperty = DependencyProperty.Register(
        nameof(Shell),
        typeof(ShellViewModel),
        typeof(ServicesView),
        new PropertyMetadata(null));

    public ServicesView()
    {
        InitializeComponent();
    }

    public ShellViewModel? Shell
    {
        get => (ShellViewModel?)GetValue(ShellProperty);
        set => SetValue(ShellProperty, value);
    }

    public LanViewModel? Lan => Shell?.Lan;
}
