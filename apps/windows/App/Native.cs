using System.Runtime.InteropServices;

namespace GrouPN;

/// <summary>
/// The few Win32 calls the app makes itself: finding the tray icon and the taskbar for the
/// popup, fronting windows, sizing for DPI, waiting during the single-instance handover, and
/// hearing the end of the session.
/// </summary>
internal static class Native
{
    public const uint DefaultDpi = 96;
    public const uint AbmGetTaskbarPos = 5;
    public const uint MonitorDefaultToNull = 0;
    public const uint MonitorDefaultToPrimary = 1;
    public const int MdtEffectiveDpi = 0;
    public const int DwmwaExtendedFrameBounds = 9;
    public const int DwmwaWindowCornerPreference = 33;
    public const int DwmwaBorderColor = 34;
    public const int DwmwcpRound = 2;
    public const int DwmwaColorDefault = unchecked((int)0xFFFFFFFF);
    public const uint WmQueryEndSession = 0x0011;
    public const uint WmEndSession = 0x0016;
    public const long EndSessionCloseApp = 0x1;

    private const int SmCxSmIcon = 49;
    private const uint CwmoDefault = 0;

    [StructLayout(LayoutKind.Sequential)]
    public struct Point
    {
        public int X;
        public int Y;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct Rect
    {
        public int Left;
        public int Top;
        public int Right;
        public int Bottom;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct AppBarData
    {
        public uint Size;
        public IntPtr Window;
        public uint CallbackMessage;
        public uint Edge;
        public Rect Rect;
        public IntPtr LParam;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct MonitorInfo
    {
        public uint Size;
        public Rect Monitor;
        public Rect Work;
        public uint Flags;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct NotifyIconIdentifier
    {
        public uint CbSize;
        public IntPtr HWnd;
        public uint UId;
        public Guid GuidItem;
    }

    /// <summary>A window procedure added with <see cref="SetWindowSubclass"/>.</summary>
    public delegate IntPtr SubclassProc(
        IntPtr hwnd,
        uint message,
        IntPtr wParam,
        IntPtr lParam,
        UIntPtr id,
        UIntPtr data);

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

    public static int Scale(double dips, uint dpi) => (int)Math.Round(dips * dpi / DefaultDpi);

    /// <summary>The small-icon size, such as the tray's, at the system DPI.</summary>
    public static int SmallIconSize() => GetSystemMetricsForDpi(SmCxSmIcon, GetDpiForSystem());

    /// <summary>Waits for <paramref name="handle"/> while still dispatching COM calls.</summary>
    public static void WaitPumping(WaitHandle handle, uint timeoutMs)
    {
        IntPtr[] handles = [handle.SafeWaitHandle.DangerousGetHandle()];
        _ = CoWaitForMultipleObjects(CwmoDefault, timeoutMs, 1, handles, out _);
    }

    [DllImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    public static extern bool SetForegroundWindow(IntPtr hwnd);

    [DllImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    public static extern bool AllowSetForegroundWindow(uint processId);

    [DllImport("user32.dll")]
    public static extern uint GetDpiForWindow(IntPtr hwnd);

    [DllImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    public static extern bool DestroyIcon(IntPtr icon);

    [DllImport("shell32.dll")]
    public static extern UIntPtr SHAppBarMessage(uint message, ref AppBarData data);

    [DllImport("user32.dll")]
    public static extern IntPtr MonitorFromRect(ref Rect rect, uint flags);

    [DllImport("user32.dll")]
    public static extern IntPtr MonitorFromPoint(Point point, uint flags);

    [DllImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    public static extern bool GetMonitorInfo(IntPtr monitor, ref MonitorInfo info);

    [DllImport("shcore.dll")]
    public static extern int GetDpiForMonitor(
        IntPtr monitor,
        int dpiType,
        out uint dpiX,
        out uint dpiY);

    [DllImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    public static extern bool GetWindowRect(IntPtr hwnd, out Rect rect);

    [DllImport("dwmapi.dll")]
    public static extern int DwmSetWindowAttribute(
        IntPtr hwnd,
        int attribute,
        ref int value,
        int size);

    [DllImport("dwmapi.dll")]
    public static extern int DwmGetWindowAttribute(
        IntPtr hwnd,
        int attribute,
        out Rect value,
        int size);

    [DllImport("comctl32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    public static extern bool SetWindowSubclass(
        IntPtr hwnd,
        SubclassProc proc,
        UIntPtr id,
        UIntPtr data);

    [DllImport("comctl32.dll")]
    public static extern IntPtr DefSubclassProc(
        IntPtr hwnd,
        uint message,
        IntPtr wParam,
        IntPtr lParam);

    [DllImport("user32.dll")]
    private static extern uint GetDpiForSystem();

    [DllImport("user32.dll")]
    private static extern int GetSystemMetricsForDpi(int index, uint dpi);

    [DllImport("shell32.dll")]
    private static extern int Shell_NotifyIconGetRect(
        ref NotifyIconIdentifier identifier,
        out Rect iconLocation);

    [DllImport("ole32.dll")]
    private static extern int CoWaitForMultipleObjects(
        uint flags,
        uint timeoutMs,
        uint count,
        IntPtr[] handles,
        out uint index);
}
