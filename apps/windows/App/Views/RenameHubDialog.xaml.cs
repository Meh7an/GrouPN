using GrouPN.ViewModels.Hubs;
using Microsoft.UI.Xaml.Controls;

namespace GrouPN.Views;

/// <summary>Stays open after a refused name, so it can be changed.</summary>
public sealed partial class RenameHubDialog : ContentDialog
{
    private readonly Func<HubRename, Task<bool>> _save;

    public RenameHubDialog(HubRename rename, Func<HubRename, Task<bool>> save)
    {
        _save = save;
        Rename = rename;
        InitializeComponent();
        Opened += (_, _) => NameBox.SelectAll();
    }

    public HubRename Rename { get; }

    private async void OnSaveClick(ContentDialog sender, ContentDialogButtonClickEventArgs args)
    {
        var deferral = args.GetDeferral();
        args.Cancel = !await _save(Rename);
        deferral.Complete();
    }

    private void OnClosing(ContentDialog sender, ContentDialogClosingEventArgs args)
    {
        if (Rename.IsSaving)
        {
            args.Cancel = true;
        }
    }
}
