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
/// The bytes read, at most <see cref="FirstRunViewModel.MaxBundleBytes"/> plus one so a larger
/// file shows as too large; null when the file could not be read.
/// </param>
public sealed record PickedFile(string Name, byte[]? Content);

/// <summary>Asks the user for a bundle file.</summary>
public interface IBundlePicker
{
    /// <summary>Returns the file, or null when the user cancelled.</summary>
    Task<PickedFile?> PickAsync();
}
