using GrouPN.Agent.V1;
using GrouPN.ViewModels;
using GrouPN.ViewModels.Lan;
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

    public static readonly DependencyProperty MessageProperty = DependencyProperty.Register(
        nameof(Message),
        typeof(MessagePage),
        typeof(LanMessageView),
        new PropertyMetadata(null));

    public LanMessageView()
    {
        InitializeComponent();
    }

    /// <summary>What to show: the Services view and the Peers view differ in it.</summary>
    public MessagePage? Message
    {
        get => (MessagePage?)GetValue(MessageProperty);
        set => SetValue(MessageProperty, value);
    }

    public ShellViewModel? Shell
    {
        get => (ShellViewModel?)GetValue(ShellProperty);
        set => SetValue(ShellProperty, value);
    }

    private void OnSwitchToLan(object sender, RoutedEventArgs args) =>
        Shell?.Status.SelectProfileCommand.Execute(Profile.Lan);
}
