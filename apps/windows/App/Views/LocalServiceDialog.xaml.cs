using GrouPN.ViewModels.Local;
using Microsoft.UI.Xaml.Controls;

namespace GrouPN.Views;

/// <summary>
/// Stays open after a refused save, so nothing typed is lost. This device's services page and
/// admin's peer services each pass their own save.
/// </summary>
public sealed partial class LocalServiceDialog : ContentDialog
{
    private readonly Func<LocalServiceEditor, Task<bool>> _save;

    public LocalServiceDialog(LocalServiceEditor editor, Func<LocalServiceEditor, Task<bool>> save)
    {
        _save = save;
        Editor = editor;
        InitializeComponent();
    }

    public LocalServiceEditor Editor { get; }

    private async void OnSaveClick(ContentDialog sender, ContentDialogButtonClickEventArgs args)
    {
        var deferral = args.GetDeferral();
        args.Cancel = !await _save(Editor);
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
