using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;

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
