using GrouPN.ViewModels.Admin;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;

namespace GrouPN.Views;

/// <summary>Stays open while the change is signed and after a refusal; closes once moved.</summary>
public sealed partial class MovePeerDialog : ContentDialog
{
    public MovePeerDialog(AdminPeersViewModel peers, AdminPeerRow row, HostField field)
    {
        Peers = peers;
        Row = row;
        Field = field;
        InitializeComponent();
    }

    public AdminPeersViewModel Peers { get; }

    public AdminPeerRow Row { get; }

    public HostField Field { get; }

    private async void OnLoaded(object sender, RoutedEventArgs args)
    {
        if (await Peers.LoadFreeAsync(Field, fillLowest: false) is { } error)
        {
            ErrorBar.Message = error;
            ErrorBar.IsOpen = true;
        }
        HostView.ShowSuggestions();
    }

    private async void OnMoveClick(ContentDialog sender, ContentDialogButtonClickEventArgs args)
    {
        var deferral = args.GetDeferral();
        ErrorBar.IsOpen = false;
        args.Cancel = !await Peers.MoveAsync(Row, Field);
        deferral.Complete();
    }

    private void OnClosing(ContentDialog sender, ContentDialogClosingEventArgs args)
    {
        if (Peers.IsBusy)
        {
            args.Cancel = true;
        }
    }
}
