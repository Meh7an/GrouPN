using System.Windows.Input;

namespace TraySpike;

/// <summary>
/// An always-enabled command. H.NotifyIcon disables WinRT events by default, so tray clicks and
/// native menu items reach the app only through commands.
/// </summary>
public sealed class RelayCommand(Action execute) : ICommand
{
    public event EventHandler? CanExecuteChanged
    {
        add { }
        remove { }
    }

    public bool CanExecute(object? parameter) => true;

    public void Execute(object? parameter) => execute();
}
