using Microsoft.UI.Dispatching;

namespace TraySpike;

/// <summary>
/// Records whether a window that was just shown ended up as the foreground window, which is the
/// spike's "opens in front N of N" measure.
/// </summary>
internal static class FrontingProbe
{
    // Activation settles asynchronously after SetForegroundWindow, so checking at once would
    // undercount.
    private static readonly TimeSpan Delay = TimeSpan.FromMilliseconds(400);

    public static void CheckLater(
        DispatcherQueue queue,
        IntPtr hwnd,
        SpikeState state,
        FrontingCount count)
    {
        var timer = queue.CreateTimer();
        timer.Interval = Delay;
        timer.IsRepeating = false;
        timer.Tick += (_, _) => state.RecordFronting(count, Native.IsForeground(hwnd));
        timer.Start();
    }
}
