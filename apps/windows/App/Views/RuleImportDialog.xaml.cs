using GrouPN.ViewModels.Rules;
using Microsoft.UI.Xaml.Controls;

namespace GrouPN.Views;

public sealed partial class RuleImportDialog : ContentDialog
{
    public RuleImportDialog(RuleImportPreview preview)
    {
        Preview = preview;
        InitializeComponent();
    }

    public RuleImportPreview Preview { get; }
}
