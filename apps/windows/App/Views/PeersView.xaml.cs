using GrouPN.ViewModels;
using GrouPN.ViewModels.Lan;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;

namespace GrouPN.Views;

public sealed partial class PeersView : UserControl
{
    public static readonly DependencyProperty ShellProperty = DependencyProperty.Register(
        nameof(Shell),
        typeof(ShellViewModel),
        typeof(PeersView),
        new PropertyMetadata(null));

    public PeersView()
    {
        InitializeComponent();
    }

    public ShellViewModel? Shell
    {
        get => (ShellViewModel?)GetValue(ShellProperty);
        set => SetValue(ShellProperty, value);
    }

    private void OnPeerClick(object sender, ItemClickEventArgs args)
    {
        if (args.ClickedItem is PeerRow row)
        {
            Shell?.OpenPeer(row.Name);
        }
    }
}
