using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Media;

namespace GrouPN.Views;

/// <summary>
/// A row in a data template cannot bind to its page, so it finds the page up the tree.
/// </summary>
internal static class Ancestors
{
    /// <summary>The nearest element at or above <paramref name="start"/> that is a T.</summary>
    public static T? Find<T>(DependencyObject start)
        where T : class
    {
        DependencyObject? node = start;
        while (node is not null and not T)
        {
            node = VisualTreeHelper.GetParent(node);
        }
        return node as T;
    }

    /// <summary>The first element under <paramref name="root"/> that is a T and matches.</summary>
    public static T? Below<T>(DependencyObject root, Func<T, bool> match)
        where T : class
    {
        if (root is T found && match(found))
        {
            return found;
        }
        for (var index = 0; index < VisualTreeHelper.GetChildrenCount(root); index++)
        {
            if (Below(VisualTreeHelper.GetChild(root, index), match) is { } inner)
            {
                return inner;
            }
        }
        return null;
    }
}
