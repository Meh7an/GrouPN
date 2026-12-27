using GrouPN.ViewModels;
using GrouPN.ViewModels.Lan;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;

namespace GrouPN.Views;

public sealed partial class PeerDetailView : UserControl, ILanHost
{
    public static readonly DependencyProperty ShellProperty = DependencyProperty.Register(
        nameof(Shell),
        typeof(ShellViewModel),
        typeof(PeerDetailView),
        new PropertyMetadata(null));

    public PeerDetailView()
    {
        InitializeComponent();
    }

    public ShellViewModel? Shell
    {
        get => (ShellViewModel?)GetValue(ShellProperty);
        set => SetValue(ShellProperty, value);
    }

    public LanViewModel? Lan => Shell?.Lan;

    private void OnCopyEntry(object sender, RoutedEventArgs args)
    {
        if (sender is Button { Tag: string address })
        {
            Shell?.Lan.CopyAddressCommand.Execute(address);
        }
    }

    private void OnCopyName(object sender, RoutedEventArgs args)
    {
        if (sender is Button { Tag: string name })
        {
            Shell?.Lan.CopyNameCommand.Execute(name);
        }
    }

    private void OnCopyAddress(object sender, RoutedEventArgs args)
    {
        if (Shell?.Lan.Detail is { Address.Length: > 0 } detail)
        {
            Shell.Lan.CopyAddressCommand.Execute(detail.Address);
        }
    }
}
