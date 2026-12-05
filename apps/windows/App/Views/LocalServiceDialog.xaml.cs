using GrouPN.ViewModels.Local;
using Microsoft.UI.Xaml.Controls;

namespace GrouPN.Views;

/// <summary>Stays open after a refused save, so nothing typed is lost.</summary>
public sealed partial class LocalServiceDialog : ContentDialog
{
    private readonly LocalServicesViewModel _local;
    private readonly LocalServiceRow? _row;

    public LocalServiceDialog(
        LocalServicesViewModel local,
        LocalServiceEditor editor,
        LocalServiceRow? row)
    {
        _local = local;
        _row = row;
        Editor = editor;
        InitializeComponent();
    }

    public LocalServiceEditor Editor { get; }

    private async void OnSaveClick(ContentDialog sender, ContentDialogButtonClickEventArgs args)
    {
        var deferral = args.GetDeferral();
        args.Cancel = !await _local.SaveEditorAsync(Editor, _row);
        deferral.Complete();
    }

    private void OnClosing(ContentDialog sender, ContentDialogClosingEventArgs args)
    {
        if (Editor.IsSaving)
        {
            args.Cancel = true;
        }
    }
}
