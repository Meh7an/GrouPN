using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using VirtualKey = Windows.System.VirtualKey;

namespace GrouPN.Views;

internal static class SuggestBoxes
{
    /// <summary>
    /// Names the text box inside <paramref name="box"/> after <paramref name="label"/>, with the
    /// box's help text. Automation properties on an AutoSuggestBox reach only its outer group,
    /// so the field a screen reader lands on had no name.
    /// </summary>
    public static void Label(AutoSuggestBox box, UIElement label) =>
        box.Loaded += (_, _) =>
        {
            if (Find<TextBox>(box) is { } editor)
            {
                AutomationProperties.SetLabeledBy(editor, label);
                AutomationProperties.SetHelpText(editor, AutomationProperties.GetHelpText(box));
            }
        };

    /// <summary>
    /// The box keeps Esc for itself, which closes the dialog everywhere else. A dialog that is
    /// busy still refuses in its Closing.
    /// </summary>
    public static void CloseDialogOnEscape(AutoSuggestBox box) =>
        box.PreviewKeyDown += (_, args) =>
        {
            if (args.Key == VirtualKey.Escape && Ancestors.Find<ContentDialog>(box) is { } dialog)
            {
                args.Handled = true;
                dialog.Hide();
            }
        };

    private static T? Find<T>(DependencyObject root)
        where T : class
    {
        var queue = new Queue<DependencyObject>([root]);
        while (queue.TryDequeue(out var node))
        {
            if (node != root && node is T found)
            {
                return found;
            }
            for (var i = 0; i < VisualTreeHelper.GetChildrenCount(node); i++)
            {
                queue.Enqueue(VisualTreeHelper.GetChild(node, i));
            }
        }
        return null;
    }
}
