using GrouPN.ViewModels;
using GrouPN.ViewModels.Admin;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;

namespace GrouPN.Views;

/// <summary>
/// Stays open while the change is signed and after a refusal, so nothing typed is lost; closes
/// once the peer is added, and the Peers page then offers its bundle.
/// </summary>
public sealed partial class AddPeerDialog : ContentDialog
{
    private readonly AdminPeersViewModel _peers;

    public AddPeerDialog(AdminPeersViewModel peers, AddPeerForm form)
    {
        _peers = peers;
        Form = form;
        InitializeComponent();
    }

    public AddPeerForm Form { get; }

    public static string NodeHint => ProductInfo.Fill(Strings.AdminPeerKindNodeHint);

    private async void OnLoaded(object sender, RoutedEventArgs args)
    {
        Form.Error = await _peers.LoadFreeAsync(Form.Host, fillLowest: true);
        HostView.ShowSuggestions();
    }

    private async void OnAddClick(ContentDialog sender, ContentDialogButtonClickEventArgs args)
    {
        var deferral = args.GetDeferral();
        args.Cancel = !await _peers.AddAsync(Form);
        deferral.Complete();
    }

    private void OnClosing(ContentDialog sender, ContentDialogClosingEventArgs args)
    {
        if (Form.IsBusy)
        {
            args.Cancel = true;
        }
    }
}
