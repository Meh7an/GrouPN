using GrouPN.ViewModels;

namespace GrouPN;

/// <summary>
/// Appends unhandled exceptions to <c>%LOCALAPPDATA%\GrouPN\crash.log</c>. An exception in a
/// tray icon callback ends the process (M0.5), and this file is the only trace it leaves. The
/// app holds no secrets, so none can reach the log.
/// </summary>
internal static class CrashLog
{
    private static readonly string Folder = Path.Combine(
        Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
        ProductInfo.Name);

    public static void Write(string source, object? exception)
    {
        try
        {
            Directory.CreateDirectory(Folder);
            File.AppendAllText(
                Path.Combine(Folder, "crash.log"),
                $"{DateTime.Now:O} {source}{Environment.NewLine}{exception}{Environment.NewLine}");
        }
        catch (IOException)
        {
            // A crash log that cannot be written must not hide the original crash.
        }
        catch (UnauthorizedAccessException)
        {
            // The same: the folder may be locked down.
        }
    }
}
