using GrouPN.ViewModels.Admin;
using Microsoft.UI.Xaml.Controls;

namespace GrouPN.Views;

/// <summary>
/// Stays open while the change is signed and after a refusal; closes once changed. The change
/// moves every device's fallback, so Enter cancels rather than signs.
/// </summary>
public sealed partial class CdnDialog : ContentDialog
{
    private readonly AdminSettingsViewModel _settings;

    public CdnDialog(AdminSettingsViewModel settings, CdnForm form)
    {
        _settings = settings;
        Form = form;
        InitializeComponent();
    }

    public CdnForm Form { get; }

    private async void OnSaveClick(ContentDialog sender, ContentDialogButtonClickEventArgs args)
    {
        var deferral = args.GetDeferral();
        args.Cancel = !await _settings.SetCdnAsync(Form);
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
