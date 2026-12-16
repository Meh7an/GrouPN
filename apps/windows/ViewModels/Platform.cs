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

/// <summary>An application the app picker offers, as the OS names it.</summary>
/// <param name="Path">The executable's full path: the id an application rule stores.</param>
/// <param name="Name">The name people know it by: the shortcut's, else the file's description.</param>
/// <param name="IsRunning">Whether a process runs it now.</param>
/// <param name="IsStoreApp">
/// Whether it is a Store app, whose path holds its version, so a rule stops matching after an
/// update.
/// </param>
public sealed record AppCandidate(string Path, string Name, bool IsRunning, bool IsStoreApp);

/// <summary>The applications on this device, for application rules.</summary>
public interface IAppCatalog
{
    /// <summary>Start menu apps and running apps, one entry per executable.</summary>
    Task<IReadOnlyList<AppCandidate>> ListAsync();

    /// <summary>Asks the user for an executable; null when they cancelled.</summary>
    Task<AppCandidate?> BrowseAsync();

    /// <summary>
    /// The name to show for a rule's executable, and whether it is on this device; a rule can
    /// come from another device's rules file.
    /// </summary>
    AppCandidate? Describe(string path);
}

/// <summary>No applications: for places with no catalog, such as tests that need none.</summary>
public sealed class NoApps : IAppCatalog
{
    public Task<IReadOnlyList<AppCandidate>> ListAsync() =>
        Task.FromResult<IReadOnlyList<AppCandidate>>([]);

    public Task<AppCandidate?> BrowseAsync() => Task.FromResult<AppCandidate?>(null);

    public AppCandidate? Describe(string path) => null;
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
