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
}
