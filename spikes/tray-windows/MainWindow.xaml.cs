using H.NotifyIcon;
using Microsoft.UI;
using Microsoft.UI.Xaml;

namespace TraySpike;

/// <summary>
/// The main window. Closing it only hides it, because the tray owns the app's lifetime and Quit
/// is the one way out.
/// </summary>
public sealed partial class MainWindow : Window
{
    private readonly SpikeState _state;
    private readonly IntPtr _hwnd;
    private bool _quitting;

    public MainWindow(SpikeContext context)
    {
        InitializeComponent();
        _state = context.State;
        _hwnd = Win32Interop.GetWindowFromWindowId(AppWindow.Id);

        Title = $"{SpikeState.ProductName} tray spike";
        AppTitleBar.Title = Title;
        ExtendsContentIntoTitleBar = true;
        SetTitleBar(AppTitleBar);
        AppWindow.SetIcon("Assets/AppIcon.ico");

        AppWindow.Closing += (_, args) =>
        {
            if (_quitting)
            {
                return;
            }
            args.Cancel = true;
            this.Hide(enableEfficiencyMode: true);
        };

        RootFrame.Navigate(typeof(MainPage), context);
    }

    public void ShowInFront()
    {
        this.Show(disableEfficiencyMode: true);
        Activate();
        Native.SetForegroundWindow(_hwnd);
        FrontingProbe.CheckLater(DispatcherQueue, _hwnd, _state, _state.MainFronting);
    }

    public void CloseForQuit()
    {
        _quitting = true;
        Close();
    }
}
