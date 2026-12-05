using GrouPN.ViewModels.Admin;
using Microsoft.UI.Xaml.Controls;

namespace GrouPN.Views;

/// <summary>
/// Stays open while the change is signed and after a refusal; closes once changed. The change
/// cuts devices off, so Enter cancels rather than signs.
/// </summary>
public sealed partial class SniDialog : ContentDialog
{
    private readonly AdminSettingsViewModel _settings;

    public SniDialog(AdminSettingsViewModel settings, SniForm form)
    {
        _settings = settings;
        Form = form;
        Impact = settings.SniImpact;
        InitializeComponent();
    }

    public SniForm Form { get; }

    public string Impact { get; }

    private async void OnSaveClick(ContentDialog sender, ContentDialogButtonClickEventArgs args)
    {
        var deferral = args.GetDeferral();
        args.Cancel = !await _settings.ChangeSniAsync(Form);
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
