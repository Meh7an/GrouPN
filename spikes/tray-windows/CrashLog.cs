namespace TraySpike;

/// <summary>
/// Appends unhandled exceptions to a file, because a packaged app has no console to print them
/// to. MSIX may redirect the path into the package's LocalCache.
/// </summary>
internal static class CrashLog
{
    private static readonly string Folder = Path.Combine(
        Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
        "GrouPNTraySpike");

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
    }
}
