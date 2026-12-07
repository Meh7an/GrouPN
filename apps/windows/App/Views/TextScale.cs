using Windows.UI.ViewManagement;

namespace GrouPN.Views;

/// <summary>
/// Windows' Text size, for the few layouts that change with it in the fixed 400 px window,
/// which never scrolls sideways (M6.2: every action stays reachable at 200%).
/// </summary>
public static class TextScale
{
    /// <summary>Above this Text size, side-by-side controls no longer fit in one line.</summary>
    private const double LargeFrom = 1.5;

    public static bool IsLarge(UISettings settings) => settings.TextScaleFactor > LargeFrom;
}
