using System.Runtime.InteropServices;

namespace TraySpike;

/// <summary>
/// The few Win32 calls the spike makes itself, so the popup's placement does not depend on
/// helpers that differ between H.NotifyIcon versions.
/// </summary>
internal static class Native
{
    private const uint TpmCenterAlign = 0x0004;
    private const uint TpmBottomAlign = 0x0020;
    private const uint TpmVertical = 0x0040;
    private const uint TpmWorkArea = 0x10000;
    private const uint MonitorDefaultToNearest = 0x2;
    private const int MdtEffectiveDpi = 0;
    private const int ErrorInsufficientBuffer = 122;
    private const uint DefaultDpi = 96;

    [StructLayout(LayoutKind.Sequential)]
    public struct Point
    {
        public int X;
        public int Y;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct Size
    {
        public int Cx;
        public int Cy;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct Rect
    {
        public int Left;
        public int Top;
        public int Right;
        public int Bottom;

        public readonly int Width => Right - Left;

        public readonly int Height => Bottom - Top;

        public readonly Point TopCenter => new() { X = (Left + Right) / 2, Y = Top };

        public readonly Rect Inflate(int by) =>
            new() { Left = Left - by, Top = Top - by, Right = Right + by, Bottom = Bottom + by };
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct NotifyIconIdentifier
    {
        public uint CbSize;
        public IntPtr HWnd;
        public uint UId;
        public Guid GuidItem;
    }

    /// <summary>
    /// The tray icon's screen rectangle, or null when the shell cannot say (for example while
    /// the icon sits in the closed overflow area).
    /// </summary>
    public static Rect? GetTrayIconRect(Guid iconId)
    {
        var id = new NotifyIconIdentifier
        {
            CbSize = (uint)Marshal.SizeOf<NotifyIconIdentifier>(),
            GuidItem = iconId,
        };
        return Shell_NotifyIconGetRect(ref id, out var rect) == 0 ? rect : null;
    }

    public static Rect CursorRect()
    {
        GetCursorPos(out var point);
        return new Rect { Left = point.X, Top = point.Y, Right = point.X + 1, Bottom = point.Y + 1 };
    }

    public static uint DpiAt(Point point)
    {
        var monitor = MonitorFromPoint(point, MonitorDefaultToNearest);
        return GetDpiForMonitor(monitor, MdtEffectiveDpi, out var dpiX, out _) == 0
            ? dpiX
            : DefaultDpi;
    }

    public static int Scale(double dips, uint dpi) => (int)Math.Round(dips * dpi / DefaultDpi);

    /// <summary>
    /// Places a popup of the given size above (or, with no room, below) the anchor, inside the
    /// work area and <paramref name="gap"/> pixels clear of it, the way the shell places its own
    /// tray flyouts.
    /// </summary>
    public static Rect PlacePopup(Rect anchor, Size size, int gap)
    {
        var exclude = anchor.Inflate(gap);
        var anchorPoint = exclude.TopCenter;
        var flags = TpmCenterAlign | TpmBottomAlign | TpmVertical | TpmWorkArea;
        var placedOk = CalculatePopupWindowPosition(
            ref anchorPoint,
            ref size,
            flags,
            ref exclude,
            out var placed);
        return placedOk
            ? placed
            : new Rect
            {
                Left = anchorPoint.X - size.Cx / 2,
                Top = anchorPoint.Y - size.Cy,
                Right = anchorPoint.X + size.Cx / 2,
                Bottom = anchorPoint.Y,
            };
    }

    public static bool IsForeground(IntPtr hwnd) => GetForegroundWindow() == hwnd;

    /// <summary>The package full name, or null when the process has no package identity.</summary>
    public static string? PackageFullName()
    {
        uint length = 0;
        if (GetCurrentPackageFullName(ref length, null) != ErrorInsufficientBuffer)
        {
            return null;
        }
        var buffer = new char[length];
        return GetCurrentPackageFullName(ref length, buffer) == 0
            ? new string(buffer, 0, (int)length - 1)
            : null;
    }

    [DllImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    public static extern bool SetForegroundWindow(IntPtr hwnd);

    [DllImport("user32.dll")]
    private static extern IntPtr GetForegroundWindow();

    [DllImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool GetCursorPos(out Point point);

    [DllImport("user32.dll")]
    private static extern IntPtr MonitorFromPoint(Point point, uint flags);

    [DllImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool CalculatePopupWindowPosition(
        ref Point anchorPoint,
        ref Size windowSize,
        uint flags,
        ref Rect excludeRect,
        out Rect popupWindowPosition);

    [DllImport("shcore.dll")]
    private static extern int GetDpiForMonitor(
        IntPtr monitor,
        int dpiType,
        out uint dpiX,
        out uint dpiY);

    [DllImport("shell32.dll")]
    private static extern int Shell_NotifyIconGetRect(
        ref NotifyIconIdentifier identifier,
        out Rect iconLocation);

    [DllImport("kernel32.dll", CharSet = CharSet.Unicode)]
    private static extern int GetCurrentPackageFullName(ref uint length, char[]? fullName);
}
