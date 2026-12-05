using GrouPN.ViewModels.Rules;
using Microsoft.UI.Xaml.Controls;

namespace GrouPN.Views;

/// <summary>Stays open after a refused save, so nothing typed is lost.</summary>
public sealed partial class RuleDialog : ContentDialog
{
    private readonly Func<RuleEditor, Task<bool>> _save;

    public RuleDialog(RuleEditor editor, Func<RuleEditor, Task<bool>> save)
    {
        _save = save;
        Editor = editor;
        InitializeComponent();
    }

    public RuleEditor Editor { get; }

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
