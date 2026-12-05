using GrouPN.Agent.V1;
using GrouPN.ViewModels;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;

namespace GrouPN.Views;

public sealed partial class LanMessageView : UserControl
{
    public static readonly DependencyProperty ShellProperty = DependencyProperty.Register(
        nameof(Shell),
        typeof(ShellViewModel),
        typeof(LanMessageView),
        new PropertyMetadata(null));

    public LanMessageView()
    {
        InitializeComponent();
    }

    public ShellViewModel? Shell
    {
        get => (ShellViewModel?)GetValue(ShellProperty);
        set => SetValue(ShellProperty, value);
    }

    private void OnSwitchToLan(object sender, RoutedEventArgs args) =>
        Shell?.Status.SelectProfileCommand.Execute(Profile.Lan);
}
