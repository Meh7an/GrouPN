using System.Diagnostics;
using Microsoft.UI.Dispatching;
using Microsoft.UI.Xaml;
using Microsoft.Windows.AppLifecycle;

namespace GrouPN;

/// <summary>
/// The entry point, replacing the one XAML generates so a second launch hands over to the
/// running app, which brings its window to the front, instead of adding a second tray icon.
/// </summary>
public static class Program
{
    private const string InstanceKey = "GrouPN.App";
    // A running app that does not take the handover within this time is left alone.
    private const uint RedirectTimeoutMs = 5000;

    /// <summary>Raised, off the UI thread, when another launch handed over to this one.</summary>
    public static event EventHandler? LaunchedAgain;

    [STAThread]
    private static int Main()
    {
        WinRT.ComWrappersSupport.InitializeComWrappers();
        if (HandedOver())
        {
            return 0;
        }
        Application.Start(_ =>
        {
            var context = new DispatcherQueueSynchronizationContext(
                DispatcherQueue.GetForCurrentThread());
            SynchronizationContext.SetSynchronizationContext(context);
            // XAML keeps the application once it is constructed.
            new App();
        });
        return 0;
    }

    private static bool HandedOver()
    {
        var main = AppInstance.FindOrRegisterForKey(InstanceKey);
        if (main.IsCurrent)
        {
            main.Activated += (_, _) => LaunchedAgain?.Invoke(null, EventArgs.Empty);
            return false;
        }

        var activation = AppInstance.GetCurrent().GetActivatedEventArgs();
        // The running app may take the foreground only if this process, which has it, allows.
        Native.AllowSetForegroundWindow((uint)main.ProcessId);
        // The handover is a COM call that must not block this STA thread's message pump, so it
        // runs on the pool while this thread waits with CoWaitForMultipleObjects.
        using var done = new ManualResetEvent(false);
        _ = Task.Run(async () =>
        {
            try
            {
                await main.RedirectActivationToAsync(activation);
            }
            catch (Exception error)
            {
                Debug.WriteLine($"redirect failed: {error}");
            }
            finally
            {
                done.Set();
            }
        });
        Native.WaitPumping(done, RedirectTimeoutMs);
        return true;
    }
}
