namespace GrouPN.ViewModels.Flyout;

/// <summary>
/// Where the tray popup sits next to the taskbar and where its slide starts, as Allot's flyout
/// does. Sizes are effective pixels; results are physical pixels for the monitor whose scale is
/// given.
/// </summary>
public static class FlyoutPlacement
{
    /// <summary>The popup's width (design: the tray popup is 360 wide).</summary>
    public const double Width = 360;

    public const double MaxHeight = 640;

    public const double MaxWorkAreaFraction = 0.7;

    /// <summary>The gap between the popup and the work area's edges.</summary>
    public const double EdgeMargin = 12;

    /// <summary>The popup's height for its content: at most 640, or 70% of the work area.</summary>
    public static double ClampHeight(double contentHeight, double workAreaHeight) =>
        Math.Min(contentHeight, Math.Min(MaxHeight, workAreaHeight * MaxWorkAreaFraction));

    /// <summary>
    /// The tray-corner rectangle, 12 px in from the work area's corner next to the tray: the
    /// right end of a bottom or top taskbar, and the end of a side taskbar that holds the icon.
    /// </summary>
    /// <param name="workArea">The work area of the taskbar's monitor.</param>
    /// <param name="edge">The edge the taskbar is on.</param>
    /// <param name="scale">That monitor's scale.</param>
    /// <param name="contentHeight">The content's height in effective pixels.</param>
    /// <param name="iconY">The tray icon's vertical centre, when Windows reports it.</param>
    public static PixelRect TrayCorner(
        PixelRect workArea,
        TaskbarEdge edge,
        double scale,
        double contentHeight,
        int? iconY = null)
    {
        var height = ClampHeight(contentHeight, workArea.Height / scale);
        var widthPx = ToPixels(Width, scale);
        var heightPx = ToPixels(height, scale);
        var marginPx = ToPixels(EdgeMargin, scale);

        var x = edge == TaskbarEdge.Left
            ? workArea.X + marginPx
            : workArea.Right - marginPx - widthPx;
        var y = OpensAtTop(edge, workArea, iconY)
            ? workArea.Y + marginPx
            : workArea.Bottom - marginPx - heightPx;
        return new PixelRect(x, y, widthPx, heightPx);
    }

    /// <summary>
    /// Whether the popup opens at the top: always for a top taskbar, never for a bottom one,
    /// and for a side taskbar when the icon is in the upper half of the work area. With no
    /// icon position, the bottom end, where Windows puts the tray.
    /// </summary>
    public static bool OpensAtTop(TaskbarEdge edge, PixelRect workArea, int? iconY) =>
        edge switch
        {
            TaskbarEdge.Top => true,
            TaskbarEdge.Bottom => false,
            _ => iconY is { } y && 2 * y < (2 * workArea.Y) + workArea.Height,
        };

    /// <summary>
    /// Where the open slide starts and the close slide ends: just past the work area's edge on
    /// the taskbar's side, so the topmost taskbar covers the popup there.
    /// </summary>
    public static PixelRect SlideOrigin(PixelRect target, PixelRect workArea, TaskbarEdge edge) =>
        edge switch
        {
            TaskbarEdge.Top => target with { Y = workArea.Y - target.Height },
            TaskbarEdge.Left => target with { X = workArea.X - target.Width },
            TaskbarEdge.Right => target with { X = workArea.Right },
            _ => target with { Y = workArea.Bottom },
        };

    /// <summary>
    /// The part of a slide origin that reaches past the monitor on the taskbar's side. A
    /// monitor there would show the popup during the slide, so it appears in place instead.
    /// </summary>
    /// <returns>Null when the origin stays on its monitor.</returns>
    public static PixelRect? Overhang(PixelRect origin, PixelRect monitor, TaskbarEdge edge)
    {
        var overhang = edge switch
        {
            TaskbarEdge.Top => origin with { Height = monitor.Y - origin.Y },
            TaskbarEdge.Left => origin with { Width = monitor.X - origin.X },
            TaskbarEdge.Right => origin with
            {
                X = monitor.Right,
                Width = origin.Right - monitor.Right,
            },
            _ => origin with { Y = monitor.Bottom, Height = origin.Bottom - monitor.Bottom },
        };
        return overhang.Width > 0 && overhang.Height > 0 ? overhang : null;
    }

    /// <summary>
    /// A point on the way from <paramref name="from"/> to <paramref name="to"/>; only the
    /// position moves, so each frame of a slide is one cheap window move.
    /// </summary>
    public static PixelRect Between(PixelRect from, PixelRect to, double progress) =>
        to with
        {
            X = (int)Math.Round(from.X + ((to.X - from.X) * progress)),
            Y = (int)Math.Round(from.Y + ((to.Y - from.Y) * progress)),
        };

    public static int ToPixels(double effective, double scale) =>
        (int)Math.Round(effective * scale, MidpointRounding.AwayFromZero);
}
