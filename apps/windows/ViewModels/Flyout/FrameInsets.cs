namespace GrouPN.ViewModels.Flyout;

/// <summary>
/// The invisible frame between a window's rectangle and its visible edge (7 px at 100%, 9 px at
/// 150%). The popup is placed by its visible edge, so its gap to the taskbar and the screen edges
/// is exactly the margin, as Allot's flyout is.
/// </summary>
public readonly record struct FrameInsets(int Left, int Top, int Right, int Bottom)
{
    /// <summary>The window rectangle whose visible edge is <paramref name="visible"/>.</summary>
    public PixelRect Around(PixelRect visible) =>
        new(
            visible.X - Left,
            visible.Y - Top,
            visible.Width + Left + Right,
            visible.Height + Top + Bottom);

    /// <summary>The insets of a window from its rectangle and its visible edge.</summary>
    public static FrameInsets Between(PixelRect window, PixelRect visible) =>
        new(
            visible.X - window.X,
            visible.Y - window.Y,
            window.Right - visible.Right,
            window.Bottom - visible.Bottom);
}
