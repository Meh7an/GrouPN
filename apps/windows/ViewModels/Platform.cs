namespace GrouPN.ViewModels;

/// <summary>Waits, the way <see cref="Task.Delay(TimeSpan, CancellationToken)"/> does.</summary>
/// <remarks>Tests pass their own, so retries and notices need no real time.</remarks>
public delegate Task Delay(TimeSpan duration, CancellationToken cancellationToken);

/// <summary>The system clipboard.</summary>
public interface IClipboard
{
    void SetText(string text);
}

/// <summary>Opens a link in the user's default app, such as a browser.</summary>
public interface ILauncher
{
    /// <summary>Returns false when nothing could open it.</summary>
    Task<bool> OpenAsync(Uri uri);
}

/// <summary>A file the user picked or dropped.</summary>
/// <param name="Name">The file name, without its folder.</param>
/// <param name="Content">
/// The bytes read, at most <see cref="MaxBytes"/> plus one so a larger file shows as too large;
/// null when the file could not be read.
/// </param>
public sealed record PickedFile(string Name, byte[]? Content)
{
    /// <summary>
    /// The largest file the app reads, a bundle or a rules file; real ones are a few kilobytes.
    /// </summary>
    public const int MaxBytes = 1024 * 1024;
}

/// <summary>Asks the user for a file to read: a bundle, or a rules file.</summary>
public interface IFilePicker
{
    /// <summary>Returns the file, or null when the user cancelled.</summary>
    Task<PickedFile?> PickAsync();
}

/// <summary>How saving an exported file ended.</summary>
public enum SaveResult
{
    Saved,
    Cancelled,
    /// <summary>A profile file is in the folder already; nothing was written.</summary>
    Exists,
    Failed,
}

/// <summary>
/// Saves files the agent exported where the user picks: one file (a node's bundle, the rules
/// file) through a save dialog, which asks before replacing a file, or a phone's several
/// profiles into a folder.
/// </summary>
public interface IFileSaver
{
    /// <summary>
    /// Writes each file under its own name with any folder part dropped. In a folder, nothing is
    /// written when any file would replace one.
    /// </summary>
    Task<SaveResult> SaveAsync(IReadOnlyList<GrouPN.Agent.V1.ExportedFile> files);
}
