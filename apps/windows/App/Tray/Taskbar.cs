using System.Runtime.InteropServices;
using GrouPN.ViewModels.Flyout;

namespace GrouPN.Tray;

/// <summary>
/// Reads where the taskbar holding the tray is (as Allot does). Windows 11 can move it to any
/// edge while the app runs, so the popup reads it again at each open.
/// </summary>
internal static class Taskbar
{
    /// <summary>
    /// The taskbar's edge, rectangle and monitor now. When Windows reports no taskbar, the
    /// primary monitor and its work area stand in, and the edge comes from the work area.
    /// </summary>
    public static TaskbarPlace Read()
    {
        // ABM_GETTASKBARPOS documents only rc; the edge comes from that rectangle instead of
        // uEdge, which the documentation does not promise to fill.
        var data = new Native.AppBarData { Size = (uint)Marshal.SizeOf<Native.AppBarData>() };
        var found = Native.SHAppBarMessage(Native.AbmGetTaskbarPos, ref data) != UIntPtr.Zero;
        PixelRect? bounds = found ? ToPixelRect(data.Rect) : null;

        var monitor = found
            ? Native.MonitorFromRect(ref data.Rect, Native.MonitorDefaultToPrimary)
            : Native.MonitorFromPoint(default, Native.MonitorDefaultToPrimary);
        var info = new Native.MonitorInfo { Size = (uint)Marshal.SizeOf<Native.MonitorInfo>() };
        var (monitorBounds, workArea) = Native.GetMonitorInfo(monitor, ref info)
            ? (ToPixelRect(info.Monitor), ToPixelRect(info.Work))
            : PrimaryArea();
        return new TaskbarPlace(
            TaskbarEdges.Resolve(bounds, workArea, monitorBounds),
            bounds,
            monitorBounds,
            workArea,
            ScaleOf(monitor));
    }

    /// <summary>Whether any monitor shows part of <paramref name="rect"/>.</summary>
    public static bool IsOnAMonitor(PixelRect rect)
    {
        var native = new Native.Rect
        {
            Left = rect.X,
            Top = rect.Y,
            Right = rect.Right,
            Bottom = rect.Bottom,
        };
        return Native.MonitorFromRect(ref native, Native.MonitorDefaultToNull) != IntPtr.Zero;
    }

    private static double ScaleOf(IntPtr monitor) =>
        Native.GetDpiForMonitor(monitor, Native.MdtEffectiveDpi, out var dpi, out _) == 0
            ? dpi / (double)Native.DefaultDpi
            : 1.0;

    private static (PixelRect Monitor, PixelRect WorkArea) PrimaryArea()
    {
        var primary = Microsoft.UI.Windowing.DisplayArea.Primary;
        return (ToPixelRect(primary.OuterBounds), ToPixelRect(primary.WorkArea));
    }

    private static PixelRect ToPixelRect(Native.Rect rect) =>
        new(rect.Left, rect.Top, rect.Right - rect.Left, rect.Bottom - rect.Top);

    private static PixelRect ToPixelRect(Windows.Graphics.RectInt32 rect) =>
        new(rect.X, rect.Y, rect.Width, rect.Height);
}
